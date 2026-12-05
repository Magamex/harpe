"use strict";

const params = new URLSearchParams(window.location.search);
const session = params.get("session") || "";
const allowInput = document.body.dataset.allowInput === "true";
const allowResize = document.body.dataset.allowResize === "true";
const statusEl = document.getElementById("status");
const banner = document.getElementById("banner");
const attachButton = document.getElementById("attach");
const detachButton = document.getElementById("detach");
const reconnectButton = document.getElementById("reconnect");

const term = new window.Terminal({
  cursorBlink: true,
  convertEol: false,
  scrollback: 5000,
  theme: { background: "#000000" },
});
const fit = new window.FitAddon.FitAddon();
term.loadAddon(fit);
term.open(document.getElementById("terminal"));

let socket = null;
let attempts = 0;
let retry = null;
let closedByUser = false;

function setStatus(text) {
  statusEl.textContent = text;
}

function showBanner(text) {
  banner.hidden = !text;
  banner.textContent = text || "";
  applyFit(false);
}

function updateButtons() {
  attachButton.disabled = socket !== null && socket.readyState === WebSocket.OPEN;
  detachButton.disabled = socket === null;
}

let interval = null;

function resetSession() {
  term.reset();
  applyFit(false);
}

function base64(bytes) {
  let text = "";
  for (const byte of bytes) text += String.fromCharCode(byte);
  return btoa(text);
}

function bytes(base64Text) {
  const raw = atob(base64Text);
  const out = new Uint8Array(raw.length);
  for (let i = 0; i < raw.length; i += 1) out[i] = raw.charCodeAt(i);
  return out;
}

function send(frame) {
  if (!socket || socket.readyState !== WebSocket.OPEN) return;
  socket.send(JSON.stringify(frame));
}

// Layout is always local: fit even without --allow-resize. The flag only
// decides whether the new size is sent to the shared PTY.
function applyFit(sendResize) {
  try {
    fit.fit();
  } catch (_) {
    return;
  }
  if (sendResize && allowResize && term.cols && term.rows) {
    send({ type: "resize", cols: term.cols, rows: term.rows });
  }
}

function scheduleReconnect() {
  if (retry !== null || closedByUser) return;
  attempts += 1;
  const delay = Math.min(attempts <= 1 ? 1000 : attempts === 2 ? 2000 : 5000, 5000);
  setStatus(`reconectando en ${delay / 1000}s`);
  retry = setTimeout(() => {
    retry = null;
    connect();
  }, delay);
}

function connect() {
  if (!session) {
    setStatus("sin sesión");
    return;
  }
  if (socket) {
    try { socket.close(); } catch (_) {}
    socket = null;
  }
  resetSession();
  setStatus("conectando…");
  const scheme = window.location.protocol === "https:" ? "wss" : "ws";
  socket = new WebSocket(`${scheme}://${window.location.host}/ws/terminal?session=${encodeURIComponent(session)}`);
  updateButtons();

  socket.onopen = () => {
    attempts = 0;
    setStatus("conectado");
    showBanner(allowInput ? "" : "sólo lectura · reiniciá con --allow-input");
    if (!allowInput) term.options.disableStdin = true;
    setStatus(allowInput ? "conectado · escritura habilitada" : "conectado · sólo lectura");
    applyFit(true);
    term.focus();
  };

  socket.onmessage = (event) => {
    let frame;
    try { frame = JSON.parse(event.data); } catch (_) { return; }
    if (frame.event !== "output" || typeof frame.data !== "string") return;
    try { term.write(bytes(frame.data)); } catch (_) {}
  };

  socket.onclose = (event) => {
    socket = null;
    updateButtons();
    if (event.code === 1008) {
      showBanner(event.reason === "read-only"
        ? "sólo lectura · reiniciá con --allow-input"
        : `requiere token del panel${event.reason ? `: ${event.reason}` : ""}`);
      setStatus(event.reason === "read-only" ? "sólo lectura" : "sin token");
      return;
    }
    if (event.code === 1011) {
      setStatus("daemon no responde");
      scheduleReconnect();
      return;
    }
    if (event.code === 1000) {
      setStatus("sesión terminada");
      return;
    }
    setStatus("desconectado");
    scheduleReconnect();
  };

  socket.onerror = () => {
    setStatus("error de conexión");
  };
}

term.onData((data) => {
  if (!allowInput) return;
  const encoded = base64(new TextEncoder().encode(data));
  send({ type: "input", data: encoded });
});

const onResize = () => applyFit(true);
window.addEventListener("resize", onResize);
if (allowResize) {
  interval = setInterval(() => applyFit(true), 1000);
}

attachButton.addEventListener("click", () => {
  closedByUser = false;
  connect();
});
detachButton.addEventListener("click", () => {
  closedByUser = true;
  if (socket) socket.close(1000, "cerrada");
  setStatus("desconectado");
});
reconnectButton.addEventListener("click", () => {
  closedByUser = false;
  attempts = 0;
  if (retry !== null) { clearTimeout(retry); retry = null; }
  connect();
});
document.getElementById("focus").addEventListener("click", () => term.focus());

async function sessions() {
  try {
    const response = await fetch("/api/state", { credentials: "same-origin" });
    if (!response.ok) return;
    const data = await response.json();
    const list = document.getElementById("session-list");
    list.textContent = "";
    const all = [];
    (data.workspaces || []).forEach((workspace) =>
      (workspace.tabs || []).forEach((tab) => all.push(...(tab.sessions || []))));
    all.push(...(data.loose || []));
    all.forEach((item) => {
      const li = document.createElement("li");
      const link = document.createElement("a");
      link.href = `/terminal?session=${encodeURIComponent(item.id)}`;
      link.textContent = item.label || item.id8 || item.id;
      li.appendChild(link);
      list.appendChild(li);
    });
    if (!all.length) {
      const li = document.createElement("li");
      li.textContent = "sin sesiones";
      list.appendChild(li);
    }
  } catch (_) {}
}

sessions();
connect();
