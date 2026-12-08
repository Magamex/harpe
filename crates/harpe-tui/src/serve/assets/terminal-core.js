"use strict";

// Shared terminal client for /terminal and /workspace: xterm, WebSocket,
// snapshot/reconnect/backoff and the input/resize/command frames. The pages
// only own their layout and status text.
(function () {
  const BACKOFF = [1000, 2000, 5000];

  function base64(bytes) {
    let text = "";
    for (const byte of bytes) text += String.fromCharCode(byte);
    return btoa(text);
  }

  function fromBase64(value) {
    const raw = atob(value);
    const out = new Uint8Array(raw.length);
    for (let i = 0; i < raw.length; i += 1) out[i] = raw.charCodeAt(i);
    return out;
  }

  class HarpeTerminal {
    constructor(options) {
      this.container = options.container;
      this.session = options.session || "";
      this.allowInput = Boolean(options.allowInput);
      this.allowResize = Boolean(options.allowResize);
      this.onStatus = options.onStatus || (() => {});
      this.onBanner = options.onBanner || (() => {});
      this.onCommandError = options.onCommandError || (() => {});
      this.socket = null;
      this.attempts = 0;
      this.retry = null;
      this.closedByUser = false;
      this.term = new window.Terminal({
        cursorBlink: true,
        convertEol: false,
        scrollback: 5000,
        theme: { background: "#000000" },
        disableStdin: !this.allowInput,
      });
      this.fitAddon = new window.FitAddon.FitAddon();
      this.term.loadAddon(this.fitAddon);
      this.term.open(this.container);
      this.term.onData((data) => {
        if (!this.allowInput) return;
        this.send({ type: "input", data: base64(new TextEncoder().encode(data)) });
      });
      this.onWindowResize = () => this.applyFit(true);
      window.addEventListener("resize", this.onWindowResize);
    }

    applyFit(sendResize) {
      try {
        this.fitAddon.fit();
      } catch (_) {
        return;
      }
      if (sendResize && this.allowResize && this.term.cols && this.term.rows) {
        this.send({
          type: "resize",
          cols: this.term.cols,
          rows: this.term.rows,
        });
      }
    }

    status(text) {
      this.onStatus(text);
    }

    banner(text) {
      this.onBanner(text);
    }

    setSession(session) {
      if (this.session === session) return;
      this.session = session;
      this.connect();
    }

    /// Opt-in read-only: xterm's `disableStdin` leaves the helper textarea
    /// focusable; this page wants it not focusable nor editable. `/terminal`
    /// and `/workspace` do not call it.
    setReadOnly(readOnly) {
      const textarea =
        this.term.textarea || this.container.querySelector(".xterm-helper-textarea");
      if (!textarea) return;
      textarea.readOnly = Boolean(readOnly);
      textarea.tabIndex = readOnly ? -1 : 0;
      if (readOnly) {
        textarea.setAttribute("readonly", "");
        try { textarea.blur(); } catch (_) {}
      } else {
        textarea.removeAttribute("readonly");
      }
    }

    connect() {
      if (!this.session) {
        this.status("sin sesión");
        return;
      }
      if (this.retry !== null) {
        clearTimeout(this.retry);
        this.retry = null;
      }
      if (this.socket) {
        // Drop the old socket before the new one exists: its close handler
        // sees `this.socket !== socket` and must not schedule a reconnect.
        const previous = this.socket;
        this.socket = null;
        try { previous.close(); } catch (_) {}
      }
      this.closedByUser = false;
      this.term.reset();
      this.applyFit(false);
      this.status("conectando…");
      const scheme = window.location.protocol === "https:" ? "wss" : "ws";
      const socket = new WebSocket(
        `${scheme}://${window.location.host}/ws/terminal?session=${encodeURIComponent(this.session)}`
      );
      this.socket = socket;

      socket.onopen = () => {
        this.attempts = 0;
        this.status(this.allowInput ? "conectado · escritura habilitada" : "conectado · sólo lectura");
        this.banner(this.allowInput ? "" : "sólo lectura · reiniciá con --allow-input");
        this.applyFit(true);
        this.term.focus();
      };

      socket.onmessage = (event) => {
        let frame;
        try { frame = JSON.parse(event.data); } catch (_) { return; }
        if (frame.event === "command-error") {
          this.onCommandError(frame.reason || "command-error");
          return;
        }
        if (frame.event !== "output" || typeof frame.data !== "string") return;
        try { this.term.write(fromBase64(frame.data)); } catch (_) {}
      };

      socket.onclose = (event) => {
        // A socket that is no longer the current one was replaced on purpose;
        // never reconnect on its behalf.
        if (this.socket !== socket) return;
        this.socket = null;
        if (event.code === 1008) {
          this.banner(
            event.reason === "read-only"
              ? "sólo lectura · reiniciá con --allow-input"
              : `requiere token del panel${event.reason ? `: ${event.reason}` : ""}`
          );
          this.status(event.reason === "read-only" ? "sólo lectura" : "sin token");
          return;
        }
        if (event.code === 1011) {
          this.status("daemon no responde");
          this.scheduleReconnect();
          return;
        }
        if (event.code === 1000) {
          this.status("sesión terminada");
          return;
        }
        this.status("sin conexión");
        this.banner("sin conexión · límite de conexiones (8) o daemon");
        this.scheduleReconnect();
      };

      socket.onerror = () => {
        this.status("error de conexión");
      };
    }

    scheduleReconnect() {
      if (this.closedByUser || this.retry !== null) return;
      const delay = BACKOFF[Math.min(this.attempts, BACKOFF.length - 1)];
      this.attempts += 1;
      this.status(`reconectando en ${delay / 1000}s`);
      this.retry = setTimeout(() => {
        this.retry = null;
        this.connect();
      }, delay);
    }

    detach() {
      this.closedByUser = true;
      if (this.retry !== null) {
        clearTimeout(this.retry);
        this.retry = null;
      }
      if (this.socket) {
        try { this.socket.close(1000, "cerrada"); } catch (_) {}
        this.socket = null;
      }
      this.status("desconectado");
    }

    destroy() {
      this.detach();
      window.removeEventListener("resize", this.onWindowResize);
    }

    send(frame) {
      if (!this.socket || this.socket.readyState !== WebSocket.OPEN) return;
      this.socket.send(JSON.stringify(frame));
    }

    sendCommand(id, vars) {
      this.send({ type: "command", id, vars });
    }

    focus() {
      this.term.focus();
    }
  }

  window.HarpeTerminal = HarpeTerminal;
})();
