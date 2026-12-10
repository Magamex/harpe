#!/usr/bin/env node
// E2E reproducible de la cola de avisos de bandeja (0.27, item 35 / deuda item 36).
//
// Levanta el entorno real (daemon `harpe server serve`, `harpe serve` sobre un
// fixture git, Edge headless por CDP), concede el permiso de notificaciones con
// `Browser.grantPermissions` y recorre los cinco casos del contrato más el
// título, el permiso y los 390 px.
//
// No toca código, no commitea y no usa producción. Todo lo que crea vive bajo
// %TEMP% (fixtures) y bajo target/e2e-avisos-0.27/ (capturas y JSON, ya
// ignorado por git); el script se puede correr de nuevo y deja un veredicto por
// caso.
//
// Uso:
//   node scripts/e2e-avisos-0.27.mjs [--harpe <ruta>] [--out <dir>]
//        [--commit <hash aprobado>] [--only <subcadena>] [--keep] [--verbose]
//
// `--commit` fija el hash aprobado: si el checkout no está en ese commit, el
// script se detiene con BLOQUEADO. Sin `--commit` registra el HEAD actual.
//
// Salida: 0 = PASA, 1 = FALLA o INCONCLUSO, 2 = BLOQUEADO.

import { spawn, spawnSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.resolve(HERE, "..");
const EDGE_CANDIDATES = [
  "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe",
  "C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe",
  "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
  "C:\\Program Files (x86)\\Google\\Chrome\\Application\\chrome.exe",
];
const EDGE = EDGE_CANDIDATES.find((candidate) => fs.existsSync(candidate)) || null;
const TOKEN = "e2e-avisos-token";

let NEXT = 0;
const STAMP = new Date().toISOString().replace(/[:.]/g, "-");

function parseArgs(argv) {
  const out = { keep: false, verbose: false };
  for (let i = 0; i < argv.length; i += 1) {
    const flag = argv[i];
    const value = () => {
      i += 1;
      if (i >= argv.length) throw new Error(`falta el valor de ${flag}`);
      return argv[i];
    };
    if (flag === "--harpe") out.harpe = value();
    else if (flag === "--out") out.out = value();
    else if (flag === "--commit") out.commit = value();
    else if (flag === "--only") out.only = value();
    else if (flag === "--keep") out.keep = true;
    else if (flag === "--verbose") out.verbose = true;
    else if (flag === "--help" || flag === "-h") out.help = true;
    else throw new Error(`argumento desconocido: ${flag}`);
  }
  return out;
}

const OPTIONS = parseArgs(process.argv.slice(2));
if (OPTIONS.help) {
  console.log(
    [
      "node scripts/e2e-avisos-0.27.mjs [--harpe <ruta>] [--out <dir>]",
      "     [--commit <hash aprobado>] [--only <subcadena>] [--keep] [--verbose]",
      "",
      "Deja evidencia en target/e2e-avisos-0.27/<fecha>/ y un RESULTADOS.md.",
    ].join("\n"),
  );
  process.exit(0);
}

const HARPE = path.resolve(OPTIONS.harpe || path.join(REPO, "target", "release", "harpe.exe"));
const OUT = path.resolve(
  OPTIONS.out || path.join(REPO, "target", "e2e-avisos-0.27", STAMP),
);
const EXPECTED_COMMIT = OPTIONS.commit || null; // pin opcional: el hash aprobado de la auditoría
const COMMANDS_LOG = path.join(OUT, "commands.log");
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

class Blocked extends Error {}
class TimeoutError extends Error {}

function sha256(buffer) {
  return crypto.createHash("sha256").update(buffer).digest("hex");
}

function quote(arg) {
  return /[\s"]/.test(arg) ? `"${arg.replaceAll('"', '\\"')}"` : arg;
}

function logCommand(text) {
  fs.appendFileSync(COMMANDS_LOG, `${new Date().toISOString()} ${text}\n`);
}

function run(program, args, options = {}) {
  const { cwd, timeout = 30_000, quiet = false, allowFail = false, env } = options;
  if (!quiet) logCommand(`[cwd=${cwd || process.cwd()}] ${program} ${args.map(quote).join(" ")}`);
  const result = spawnSync(program, args, {
    cwd,
    timeout,
    encoding: "utf8",
    windowsHide: true,
    env: env || process.env,
  });
  if (result.error) {
    if (allowFail) return { status: -1, stdout: "", stderr: String(result.error) };
    throw new Error(`${program} no se pudo ejecutar: ${result.error.message}`);
  }
  if (result.status !== 0 && !allowFail) {
    throw new Error(
      `${program} ${args.join(" ")} falló (${result.status}):\n${String(result.stderr).slice(0, 2000)}`,
    );
  }
  return { status: result.status, stdout: result.stdout || "", stderr: result.stderr || "" };
}

function harpe(args, options = {}) {
  return run(HARPE, args, options);
}

function extractJson(text) {
  const start = text.indexOf("{");
  const end = text.lastIndexOf("}");
  if (start < 0 || end <= start) throw new Error(`sin JSON en la salida: ${text.slice(0, 300)}`);
  return JSON.parse(text.slice(start, end + 1));
}

async function waitFor(description, probe, timeout = 20_000, interval = 250) {
  const started = Date.now();
  let lastError = null;
  for (;;) {
    try {
      const value = await probe();
      if (value) return { ms: Date.now() - started, value };
      lastError = null;
    } catch (error) {
      lastError = error;
    }
    if (Date.now() - started > timeout) {
      throw new TimeoutError(
        `tiempo agotado (${timeout} ms) esperando ${description}` +
          (lastError ? `: ${lastError.message}` : ""),
      );
    }
    await sleep(interval);
  }
}

function killTree(child) {
  if (!child || child.pid == null) return;
  if (process.platform === "win32") {
    spawnSync("taskkill", ["/PID", String(child.pid), "/T", "/F"], {
      stdio: "ignore",
      windowsHide: true,
    });
    return;
  }
  try {
    process.kill(-child.pid, "SIGKILL");
  } catch {
    try {
      child.kill("SIGKILL");
    } catch {
      // ya estaba muerto
    }
  }
}

function uniquePipe(kind) {
  NEXT += 1;
  return `\\\\.\\pipe\\harpe-e2e-${kind}-${process.pid}-${NEXT}`;
}

function newLogPair(dir, label) {
  fs.mkdirSync(dir, { recursive: true });
  const outPath = path.join(dir, `${label}.out.log`);
  const errPath = path.join(dir, `${label}.err.log`);
  return {
    outPath,
    errPath,
    outFd: fs.openSync(outPath, "a"),
    errFd: fs.openSync(errPath, "a"),
    readOut() {
      return fs.existsSync(outPath) ? fs.readFileSync(outPath, "utf8") : "";
    },
    close() {
      for (const fd of [this.outFd, this.errFd]) {
        try {
          fs.closeSync(fd);
        } catch {
          // ya cerrado
        }
      }
    },
  };
}

// ---------------------------------------------------------------------------
// Fixture: repo git con un cambio sin commitear, `.harpe` ignorado, recibo ok
// congelado. Todo en %TEMP% y con prefijo E2E para poder limpiarlo.
// ---------------------------------------------------------------------------

class Fixture {
  constructor(label) {
    this.label = label;
    this.root = fs.mkdtempSync(path.join(os.tmpdir(), `harpe-e2e-${label}-`));
    this.stateDir = path.join(this.root, ".harpe");
    this.pipe = uniquePipe(label);
    this.proxyPipe = uniquePipe(`${label}-proxy`);
    fs.mkdirSync(path.join(this.stateDir, "reviews"), { recursive: true });
    fs.mkdirSync(path.join(this.stateDir, "receipts"), { recursive: true });
    fs.writeFileSync(path.join(this.root, ".gitignore"), ".harpe/\n");
    fs.writeFileSync(path.join(this.root, "README.md"), "semilla E2E\n");
    this.git(["init", "-q"]);
    this.git(["add", "-A"]);
    this.git([
      "-c",
      "user.name=E2E",
      "-c",
      "user.email=e2e@test.invalid",
      "-c",
      "commit.gpgsign=false",
      "commit",
      "-q",
      "-m",
      "seed E2E",
    ]);
    fs.appendFileSync(path.join(this.root, "README.md"), "cambio sin commitear E2E\n");
  }

  git(args) {
    return run("git", args, { cwd: this.root, quiet: true });
  }

  /** Cambio nuevo en el repo: el candidato de review cambia. */
  change(text) {
    fs.appendFileSync(path.join(this.root, "README.md"), `${text}\n`);
  }

  /**
   * `harpe review freeze --approve` desde la raíz del fixture (el `--dir`
   * global resuelve `.harpe` contra el cwd) y recibo `ok` para ese candidato.
   */
  freezeAndReceipt() {
    const frozen = extractJson(
      harpe(["review", "freeze", "--repo", this.root, "--approve"], { cwd: this.root }).stdout,
    );
    this.candidate = frozen.candidate;
    this.writeReceipt(frozen.candidate);
    return frozen;
  }

  writeReceipt(candidate) {
    const date = new Date().toISOString().slice(0, 10);
    const id = `${date}-${candidate.slice(0, 12)}-${crypto.randomBytes(4).toString("hex")}`;
    const receipt = {
      id,
      date,
      candidate,
      verdict: "ok",
      passed: 1,
      failed: 0,
      checks: [],
    };
    fs.writeFileSync(
      path.join(this.stateDir, "receipts", `${id}.json`),
      JSON.stringify(receipt),
    );
    return id;
  }

  ackExists(candidate = this.candidate) {
    return fs.existsSync(path.join(this.stateDir, "reviews", `${candidate}.ack.json`));
  }

  cleanup(keep) {
    if (!keep) {
      fs.rmSync(this.root, { recursive: true, force: true, maxRetries: 5 });
    }
  }
}

// ---------------------------------------------------------------------------
// Daemon real (`harpe server serve`) en un pipe propio.
// ---------------------------------------------------------------------------

class Daemon {
  constructor(fixture, logsDir, label) {
    this.fixture = fixture;
    this.pipe = fixture.pipe;
    this.label = `${label}-daemon`;
    this.logs = newLogPair(logsDir, this.label);
    this.child = null;
  }

  list() {
    const result = run(HARPE, ["server", "list", "--pipe", this.pipe], {
      quiet: true,
      allowFail: true,
    });
    if (result.status !== 0) return null;
    try {
      return JSON.parse(result.stdout);
    } catch {
      return null;
    }
  }

  async start() {
    this.child = spawn(HARPE, ["server", "serve", "--pipe", this.pipe], {
      stdio: ["ignore", this.logs.outFd, this.logs.errFd],
      windowsHide: true,
    });
    await waitFor("el daemon en el pipe", () => this.list() !== null, 20_000, 100);
  }

  newSession() {
    const response = harpe(
      ["server", "new", "--pipe", this.pipe, "--cwd", this.fixture.root, "--", "cmd.exe", "/k", "echo E2E"],
      { timeout: 30_000 },
    );
    const info = extractJson(response.stdout);
    if (!info.id) throw new Error(`session.new sin id: ${response.stdout.slice(0, 300)}`);
    return info.id;
  }

  stop() {
    harpe(["server", "shutdown", "--pipe", this.pipe], { quiet: true, allowFail: true });
    killTree(this.child);
    this.logs.close();
  }
}

// ---------------------------------------------------------------------------
// Proxy de pipe: permite "caer" el daemon sin matar sus PTY. Reenvía líneas
// JSON entre `serve` y el daemon real; en pausa corta toda conexión.
// ---------------------------------------------------------------------------

class PipeProxy {
  constructor(target, pipe) {
    this.target = target;
    this.pipe = pipe;
    this.server = null;
    this.paused = false;
    this.pairs = new Set();
  }

  async start() {
    this.server = net.createServer((client) => {
      if (this.paused) {
        client.destroy();
        return;
      }
      const upstream = net.createConnection(this.target);
      const pair = { client, upstream };
      this.pairs.add(pair);
      const close = () => {
        client.destroy();
        upstream.destroy();
        this.pairs.delete(pair);
      };
      client.on("data", (chunk) => {
        if (!this.paused) upstream.write(chunk);
      });
      upstream.on("data", (chunk) => {
        if (!this.paused) client.write(chunk);
      });
      client.on("error", close);
      upstream.on("error", close);
      client.on("close", close);
      upstream.on("close", close);
    });
    await new Promise((resolve, reject) => {
      this.server.once("error", reject);
      this.server.listen(this.pipe, resolve);
    });
  }

  pause() {
    this.paused = true;
    for (const pair of this.pairs) {
      pair.client.destroy();
      pair.upstream.destroy();
    }
    this.pairs.clear();
  }

  resume() {
    this.paused = false;
  }

  stop() {
    this.pause();
    try {
      this.server?.close();
    } catch {
      // ya cerrado
    }
  }
}

// ---------------------------------------------------------------------------
// `harpe serve` sobre el fixture.
// ---------------------------------------------------------------------------

class Serve {
  constructor(fixture, pipe, logsDir, label) {
    this.fixture = fixture;
    this.pipe = pipe;
    this.logs = newLogPair(logsDir, `${label}-serve`);
    this.child = null;
    this.port = null;
  }

  async start(options = {}) {
    const args = [
      "serve",
      "--pipe",
      this.pipe,
      "--dir",
      this.fixture.stateDir,
      "--token",
      TOKEN,
      "--port",
      "0",
      "--allow-input",
      "--allow-start",
    ];
    if (options.allowWrite !== false) args.push("--allow-write");
    this.child = spawn(HARPE, args, {
      cwd: this.fixture.root,
      stdio: ["ignore", this.logs.outFd, this.logs.errFd],
      windowsHide: true,
    });
    const found = await waitFor(
      "la URL de serve",
      () => {
        const match = this.logs.readOut().match(/http:\/\/127\.0\.0\.1:(\d+)\/\?t=/);
        return match ? Number(match[1]) : null;
      },
      20_000,
      100,
    );
    this.port = found.value;
  }

  origin() {
    return `http://127.0.0.1:${this.port}`;
  }

  homeUrl() {
    return `${this.origin()}/home?t=${TOKEN}`;
  }

  stop() {
    killTree(this.child);
    this.logs.close();
  }
}

// ---------------------------------------------------------------------------
// CDP mínimo: WebSocket del navegador, sesión plana por target.
// ---------------------------------------------------------------------------

class Cdp {
  constructor(ws) {
    this.ws = ws;
    this.nextId = 0;
    this.pending = new Map();
    this.events = [];
    this.eventHandlers = [];
    ws.addEventListener("message", (event) => {
      const message = JSON.parse(event.data);
      if (message.id) {
        const slot = this.pending.get(message.id);
        if (!slot) return;
        this.pending.delete(message.id);
        clearTimeout(slot.timer);
        if (message.error) slot.reject(new Error(`${slot.method}: ${message.error.message}`));
        else slot.resolve(message.result || {});
        return;
      }
      this.events.push(message);
      for (const handler of this.eventHandlers) {
        try {
          handler(message);
        } catch {
          // un handler roto no corta la sesión
        }
      }
    });
  }

  static async connect(url, label) {
    const ws = new WebSocket(url);
    await new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error(`timeout conectando CDP (${label})`)), 10_000);
      ws.addEventListener("open", () => {
        clearTimeout(timer);
        resolve();
      });
      ws.addEventListener("error", (event) => {
        clearTimeout(timer);
        reject(new Error(`error CDP (${label}): ${event.message || "desconocido"}`));
      });
    });
    return new Cdp(ws);
  }

  send(method, params = {}, sessionId) {
    const id = (this.nextId += 1);
    const message = { id, method, params };
    if (sessionId) message.sessionId = sessionId;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        if (this.pending.delete(id)) reject(new TimeoutError(`timeout CDP (${method})`));
      }, 20_000);
      this.pending.set(id, {
        method,
        timer,
        resolve: (value) => {
          clearTimeout(timer);
          resolve(value);
        },
        reject: (error) => {
          clearTimeout(timer);
          reject(error);
        },
      });
      this.ws.send(JSON.stringify(message));
    });
  }

  onEvent(handler) {
    this.eventHandlers.push(handler);
  }

  close() {
    try {
      this.ws.close();
    } catch {
      // ya cerrado
    }
  }
}

const INJECTED = String.raw`
(() => {
  // Título: cada cambio real de document.title, con hora de la página.
  const pushTitle = () => {
    try {
      const log = (window.__e2eTitles = window.__e2eTitles || []);
      const last = log[log.length - 1];
      if (!last || last.title !== document.title) {
        log.push({ at: Date.now(), perf: performance.now(), title: document.title });
      }
    } catch (_) {}
  };
  document.addEventListener("DOMContentLoaded", () => {
    pushTitle();
    try {
      new MutationObserver(pushTitle).observe(document.documentElement, {
        subtree: true, childList: true, characterData: true,
      });
    } catch (_) {}
  });
  // Avisos: registrar cada intento de new Notification, sin romper permiso.
  const Native = window.Notification;
  if (typeof Native === "function") {
    const log = (window.__e2eNotifs = []);
    function Wrapped(title, options) {
      const at = Date.now();
      const perf = performance.now();
      let nativeError = null;
      try {
        return new Native(title, options);
      } catch (error) {
        nativeError = String(error);
        return {};
      } finally {
        log.push({ at, perf, title: String(title), nativeError });
      }
    }
    Object.defineProperty(Wrapped, "permission", { get: () => Native.permission });
    Wrapped.requestPermission = (...args) => Native.requestPermission(...args);
    Wrapped.prototype = Native.prototype;
    try {
      Object.defineProperty(window, "Notification", {
        value: Wrapped, writable: true, configurable: true,
      });
    } catch (_) {}
  }
})();
`;

class Browser {
  constructor(logsDir, label) {
    this.label = label;
    this.logs = newLogPair(logsDir, `${label}-edge`);
    this.child = null;
    this.cdp = null;
    this.sessionId = null;
    this.version = null;
  }

  async start(options = {}) {
    if (!fs.existsSync(EDGE)) throw new Blocked(`no hay navegador en ${EDGE}`);
    const profile = fs.mkdtempSync(path.join(os.tmpdir(), `harpe-e2e-edge-${this.label}-`));
    this.profile = profile;
    const args = [
      `--user-data-dir=${profile}`,
      "--headless=new",
      "--remote-debugging-port=0",
      "--no-first-run",
      "--no-default-browser-check",
      "--disable-gpu",
      "--disable-background-timer-throttling",
      "--disable-renderer-backgrounding",
      "--disable-backgrounding-occluded-windows",
      "--window-size=1440,900",
      "about:blank",
    ];
    this.child = spawn(EDGE, args, {
      stdio: ["ignore", this.logs.outFd, this.logs.errFd],
      windowsHide: true,
    });
    const portFile = path.join(profile, "DevToolsActivePort");
    await waitFor(`DevToolsActivePort (${this.label})`, () => fs.existsSync(portFile), 20_000, 100);
    const [port, browserPath] = fs.readFileSync(portFile, "utf8").split(/\r?\n/);
    const version = await (await fetch(`http://127.0.0.1:${port}/json/version`)).json();
    this.version = version.Browser;
    this.cdp = await Cdp.connect(version.webSocketDebuggerUrl, this.label);
    const target = await this.cdp.send("Target.createTarget", { url: "about:blank" });
    const attached = await this.cdp.send("Target.attachToTarget", {
      targetId: target.targetId,
      flatten: true,
    });
    this.sessionId = attached.sessionId;
    this.dialogs = [];
    await this.cdp.send("Page.enable", {}, this.sessionId);
    await this.cdp.send("Runtime.enable", {}, this.sessionId);
    // Los botones de acuse/congelado piden confirm(): aceptar el diálogo es el
    // clic de la persona, y sin atenderlo el renderer queda bloqueado.
    this.cdp.onEvent((event) => {
      if (event.sessionId !== this.sessionId) return;
      if (event.method === "Page.javascriptDialogOpening") {
        this.dialogs.push({
          type: event.params.type,
          message: event.params.message,
        });
        this.cdp
          .send("Page.handleJavaScriptDialog", { accept: true }, this.sessionId)
          .catch(() => {});
      }
    });
    await this.cdp.send(
      "Page.addScriptToEvaluateOnNewDocument",
      { source: INJECTED },
      this.sessionId,
    );
    if (options.permission) await this.setPermission(options.permission);
  }

  async grantNotifications(origin) {
    await this.cdp.send("Browser.grantPermissions", {
      origin,
      permissions: ["notifications"],
    });
  }

  async setPermission(setting, origin) {
    this.origin = this.origin || origin;
    await this.cdp.send("Browser.setPermission", {
      permission: { name: "notifications" },
      setting,
      origin: origin || this.origin,
    });
  }

  async eval(expression) {
    const result = await this.cdp.send(
      "Runtime.evaluate",
      { expression, returnByValue: true, awaitPromise: true },
      this.sessionId,
    );
    if (result.exceptionDetails) {
      throw new Error(
        `evaluate falló: ${result.exceptionDetails.exception?.description || result.exceptionDetails.text}`,
      );
    }
    return result.result.value;
  }

  async navigate(url) {
    await this.cdp.send("Page.navigate", { url }, this.sessionId);
    await waitFor(
      "document.readyState complete",
      async () => {
        try {
          return (await this.eval("document.readyState")) === "complete";
        } catch {
          return false;
        }
      },
      25_000,
      200,
    );
  }

  async snapshot() {
    return this.eval(String.raw`(() => {
      const q = (selector) => document.querySelector(selector);
      const notifs = (window.__e2eNotifs || []).map((row) => ({
        at: row.at, perf: row.perf, title: row.title, nativeError: row.nativeError || null,
      }));
      const inboxItems = [...document.querySelectorAll("#inbox li")];
      return {
        now: Date.now(),
        perf: performance.now(),
        title: document.title,
        inboxTitle: q("#inbox-title") ? q("#inbox-title").textContent : null,
        notify: q("#inbox-notify") ? q("#inbox-notify").textContent : null,
        status: q("#status") ? q("#status").textContent : null,
        inboxTexts: inboxItems.map((item) => item.textContent),
        more: inboxItems.filter((item) => item.classList.contains("inbox-more")).map((item) => item.textContent),
        notifCount: notifs.length,
        notifs,
        titles: (window.__e2eTitles || []).slice(-40),
      };
    })()`);
  }

  async click(selector) {
    const rect = await this.eval(`(() => {
      const node = document.querySelector(${JSON.stringify(selector)});
      if (!node) return null;
      node.scrollIntoView({ block: "center", inline: "center" });
      const box = node.getBoundingClientRect();
      return { x: box.left + box.width / 2, y: box.top + box.height / 2 };
    })()`);
    if (!rect) throw new Error(`no existe el selector ${selector}`);
    const base = { x: rect.x, y: rect.y, button: "left", clickCount: 1 };
    await this.cdp.send("Input.dispatchMouseEvent", { type: "mouseMoved", x: rect.x, y: rect.y }, this.sessionId);
    await this.cdp.send("Input.dispatchMouseEvent", { type: "mousePressed", ...base }, this.sessionId);
    await this.cdp.send("Input.dispatchMouseEvent", { type: "mouseReleased", ...base }, this.sessionId);
  }

  async setViewport(width, height) {
    await this.cdp.send(
      "Emulation.setDeviceMetricsOverride",
      { width, height, deviceScaleFactor: 1, mobile: false },
      this.sessionId,
    );
    await sleep(400);
  }

  async screenshot(name) {
    const shot = await this.cdp.send(
      "Page.captureScreenshot",
      { format: "png" },
      this.sessionId,
    );
    const file = path.join(OUT, `${name}.png`);
    fs.writeFileSync(file, Buffer.from(shot.data, "base64"));
    return file;
  }

  javascriptErrors() {
    return (this.cdp?.events || [])
      .filter((event) => event.sessionId === this.sessionId)
      .filter((event) => event.method === "Runtime.exceptionThrown")
      .map((event) => event.params?.exceptionDetails?.exception?.description || "excepción");
  }

  stop() {
    this.cdp?.close();
    killTree(this.child);
    this.logs.close();
  }

  async cleanupProfile() {
    if (!this.profile) return;
    await sleep(600);
    for (let attempt = 0; attempt < 3; attempt += 1) {
      try {
        fs.rmSync(this.profile, {
          recursive: true,
          force: true,
          maxRetries: 10,
          retryDelay: 200,
        });
        return;
      } catch {
        await sleep(400);
      }
    }
  }
}

// ---------------------------------------------------------------------------
// Escenarios
// ---------------------------------------------------------------------------

const ONLY = OPTIONS.only ? new RegExp(OPTIONS.only, "i") : null;

class Scenario {
  constructor(id, title) {
    this.id = id;
    this.title = title;
    this.checks = [];
    this.artifacts = [];
    this.notes = [];
    this.error = null;
    this.blocked = false;
    this.started = new Date().toISOString();
    this.durationMs = 0;
    this.resources = [];
  }

  check(desc, status, detail, extra = {}) {
    this.checks.push({ desc, status, detail, ...extra });
    if (OPTIONS.verbose) console.log(`  [${status}] ${desc}: ${detail}`);
    return status;
  }

  pass(desc, ok, detail) {
    return this.check(desc, ok ? "PASA" : "FALLA", detail);
  }

  note(text) {
    this.notes.push(text);
  }

  artifact(file) {
    if (file) this.artifacts.push(path.relative(OUT, file));
  }

  track(resource) {
    this.resources.push(resource);
  }
}

async function withEnv(scenario, label, options, body) {
  let fixture = null;
  let daemon = null;
  let proxy = null;
  let serve = null;
  let browser = null;
  try {
    fixture = new Fixture(label);
    scenario.track(fixture);
    daemon = new Daemon(fixture, path.join(OUT, "logs"), label);
    scenario.track(daemon);
    try {
      await daemon.start();
    } catch (error) {
      throw new Blocked(`no se pudo levantar el daemon: ${error.message}`);
    }
    const sessions = [];
    for (let index = 0; index < (options.sessions || 0); index += 1) {
      sessions.push(daemon.newSession());
    }
    let pipe = daemon.pipe;
    if (options.proxy) {
      proxy = new PipeProxy(daemon.pipe, fixture.proxyPipe);
      await proxy.start();
      pipe = fixture.proxyPipe;
    }
    serve = new Serve(fixture, pipe, path.join(OUT, "logs"), label);
    scenario.track(serve);
    try {
      await serve.start({ allowWrite: options.allowWrite !== false });
    } catch (error) {
      throw new Blocked(`no se pudo levantar serve: ${error.message}`);
    }
    browser = new Browser(path.join(OUT, "logs"), label);
    scenario.track(browser);
    try {
      await browser.start();
    } catch (error) {
      if (error instanceof Blocked) throw error;
      throw new Blocked(`no se pudo abrir el navegador: ${error.message}`);
    }
    scenario.note(`navegador: ${browser.version}`);
    browser.origin = serve.origin();
    if (options.permission === "granted") await browser.grantNotifications(serve.origin());
    else if (options.permission === "denied") await browser.setPermission("denied", serve.origin());
    await body({ fixture, daemon, proxy, serve, browser, sessions });
    if (browser.dialogs.length) {
      scenario.note(
        `diálogos aceptados: ${browser.dialogs
          .map((dialog) => dialog.message.split("\n")[0])
          .join(" | ")}`,
      );
    }
    const errors = browser.javascriptErrors();
    scenario.pass(
      "sin excepciones de JavaScript",
      errors.length === 0,
      errors.length ? errors.slice(0, 3).join(" | ") : "ninguna",
    );
  } finally {
    try {
      browser?.stop();
      await browser?.cleanupProfile();
    } catch {
      // limpieza
    }
    try {
      proxy?.stop();
    } catch {
      // limpieza
    }
    try {
      serve?.stop();
    } catch {
      // limpieza
    }
    try {
      daemon?.stop();
    } catch {
      // limpieza
    }
    await sleep(300);
    try {
      fixture?.cleanup(OPTIONS.keep);
    } catch {
      // limpieza
    }
    if (OPTIONS.keep && fixture) scenario.note(`fixture conservado en ${fixture.root}`);
  }
}

async function enableAvisos(scenario, browser) {
  await browser.click("#inbox-notify");
  const enabled = await waitFor(
    "avisos: on",
    async () => {
      const snap = await browser.snapshot();
      return snap.notify === "avisos: on" ? snap : null;
    },
    10_000,
  );
  scenario.pass(
    "avisos encendidos con permiso concedido",
    enabled.value.notify === "avisos: on",
    enabled.value.notify,
  );
  return enabled.value;
}

async function scenarioTituloCero(scenario) {
  await withEnv(scenario, "titulo-0", { permission: null }, async ({ browser, serve }) => {
    await browser.navigate(serve.homeUrl());
    const snap = await waitFor(
      "título sin pendientes",
      async () => {
        const current = await browser.snapshot();
        return current.inboxTitle === "bandeja (0)" ? current : null;
      },
      15_000,
    );
    scenario.pass("TITULO-0", snap.value.title === "harpe · home", `title=${JSON.stringify(snap.value.title)}`);
    scenario.pass("TITULO-0-lista", snap.value.inboxTexts.length === 0, `filas=${snap.value.inboxTexts.length}`);
    scenario.artifact(await browser.screenshot(`${scenario.id}-titulo-0`));
    scenario.note(`title=${JSON.stringify(snap.value.title)}`);
  });
}

async function scenarioTituloUno(scenario) {
  await withEnv(
    scenario,
    "titulo-1",
    { permission: null, sessions: 0 },
    async ({ fixture, daemon, browser, serve }) => {
      fixture.freezeAndReceipt();
      daemon.newSession();
      await browser.navigate(serve.homeUrl());
      const snap = await waitFor(
        "título (1)",
        async () => {
          const current = await browser.snapshot();
          return current.title === "(1) harpe · home" ? current : null;
        },
        20_000,
      );
      scenario.pass("TITULO-1", snap.value.title === "(1) harpe · home", `title=${JSON.stringify(snap.value.title)}`);
      scenario.pass(
        "TITULO-1-fila",
        snap.value.inboxTexts.some((text) => text.includes("acuse")),
        snap.value.inboxTexts.join(" | ") || "sin filas",
      );
      scenario.artifact(await browser.screenshot(`${scenario.id}-titulo-1`));
    },
  );
}

async function scenarioTituloDiez390(scenario) {
  await withEnv(
    scenario,
    "titulo-10",
    { permission: null },
    async ({ fixture, daemon, browser, serve }) => {
      fixture.freezeAndReceipt();
      for (let index = 0; index < 10; index += 1) daemon.newSession();
      await browser.navigate(serve.homeUrl());
      const snap = await waitFor(
        "título (10)",
        async () => {
          const current = await browser.snapshot();
          return current.title === "(10) harpe · home" ? current : null;
        },
        25_000,
      );
      scenario.pass("TITULO-10", snap.value.title === "(10) harpe · home", `title=${JSON.stringify(snap.value.title)}`);
      scenario.pass(
        "TITULO-10-contador",
        snap.value.inboxTitle === "bandeja (10)",
        `inbox=${JSON.stringify(snap.value.inboxTitle)}`,
      );
      scenario.pass(
        "TITULO-10-lista",
        snap.value.more.length === 1 && snap.value.more[0] === "+2",
        `lista=${JSON.stringify(snap.value.inboxTexts)}`,
      );
      scenario.artifact(await browser.screenshot(`${scenario.id}-titulo-10`));

      // 390 px: la bandeja se muestra como pestaña propia.
      await browser.setViewport(390, 844);
      await browser.click('#tabs button[data-tab="inbox"]');
      await waitFor(
        "bandeja visible a 390 px",
        async () =>
          browser.eval(`(() => {
            const block = document.querySelector("#inbox-block");
            return Boolean(block) && getComputedStyle(block).display !== "none";
          })()`),
        10_000,
      );
      const boxes = await browser.eval(`(() => {
        const head = document.querySelector(".inbox-head");
        const title = document.querySelector("#inbox-title");
        const button = document.querySelector("#inbox-notify");
        const a = title.getBoundingClientRect();
        const b = button.getBoundingClientRect();
        return {
          title: { left: a.left, right: a.right, top: a.top, bottom: a.bottom },
          button: { left: b.left, right: b.right, top: b.top, bottom: b.bottom },
          head: { clientWidth: head.clientWidth, scrollWidth: head.scrollWidth },
        };
      })()`);
      const overlap =
        !(boxes.title.right <= boxes.button.left ||
          boxes.button.right <= boxes.title.left ||
          boxes.title.bottom <= boxes.button.top ||
          boxes.button.bottom <= boxes.title.top);
      scenario.pass(
        "UI-390-solape",
        !overlap,
        `title=${JSON.stringify(boxes.title)} button=${JSON.stringify(boxes.button)}`,
      );
      scenario.pass(
        "UI-390-sin-desborde",
        boxes.head.scrollWidth <= boxes.head.clientWidth + 1,
        `head client=${boxes.head.clientWidth} scroll=${boxes.head.scrollWidth}`,
      );
      scenario.artifact(await browser.screenshot(`${scenario.id}-390px`));
    },
  );
}

async function scenarioAvisoUno(scenario) {
  await withEnv(
    scenario,
    "aviso-1",
    { permission: "granted" },
    async ({ fixture, daemon, browser, serve }) => {
      fixture.freezeAndReceipt();
      await browser.navigate(serve.homeUrl());
      await enableAvisos(scenario, browser);
      daemon.newSession();
      const first = await waitFor(
        "primer aviso",
        async () => {
          const current = await browser.snapshot();
          return current.notifCount >= 1 ? current : null;
        },
        25_000,
      );
      const t1 = first.value.notifs[0].at;
      scenario.pass(
        "AVISO-1-primero",
        first.value.notifCount === 1 && first.value.title === "(1) harpe · home",
        `notifs=${first.value.notifCount} title=${JSON.stringify(first.value.title)} at=${t1}`,
      );

      // Segunda fila nueva dentro del cooldown: la sesión nace con el repo ya
      // congelado, así que su condición aparece en el poll siguiente.
      daemon.newSession();
      const secondRow = await waitFor(
        "segunda fila en la bandeja",
        async () => {
          const current = await browser.snapshot();
          return current.inboxTexts.length >= 2 ? current : null;
        },
        20_000,
      );
      const tRow = secondRow.value.now;
      const withinCooldown = tRow - t1 < 10_000;
      scenario.check(
        "AVISO-1-fila-antes-del-cooldown",
        withinCooldown ? "PASA" : "INCONCLUSO",
        `segunda fila a +${tRow - t1} ms del primer aviso`,
      );
      scenario.check(
        "AVISO-1-segundo-espera",
        secondRow.value.notifCount === 1 ? "PASA" : "FALLA",
        `avisos con la fila nueva ya visible: ${secondRow.value.notifCount}`,
      );

      const second = await waitFor(
        "segundo aviso",
        async () => {
          const current = await browser.snapshot();
          return current.notifCount >= 2 ? current : null;
        },
        25_000,
      );
      const t2 = second.value.notifs[1].at;
      scenario.pass("AVISO-1-dos", second.value.notifCount === 2, `notifs=${second.value.notifCount}`);
      scenario.pass(
        "AVISO-1-no-antes-de-10s",
        t2 - t1 >= 10_000,
        `segundo a +${t2 - t1} ms del primero`,
      );
      scenario.note(
        `avisos: ${second.value.notifs.map((row) => `${row.at}:${row.title}`).join(" ; ")}`,
      );
      scenario.artifact(await browser.screenshot(`${scenario.id}-dos-avisos`));
    },
  );
}

async function scenarioAvisoDos(scenario) {
  await withEnv(
    scenario,
    "aviso-2",
    { permission: "granted" },
    async ({ fixture, daemon, browser, serve }) => {
      fixture.freezeAndReceipt();
      await browser.navigate(serve.homeUrl());
      await enableAvisos(scenario, browser);
      daemon.newSession();
      const first = await waitFor(
        "primer aviso",
        async () => {
          const current = await browser.snapshot();
          return current.notifCount >= 1 ? current : null;
        },
        25_000,
      );
      const t1 = first.value.notifs[0].at;

      daemon.newSession();
      const secondRow = await waitFor(
        "segunda fila en la bandeja",
        async () => {
          const current = await browser.snapshot();
          return current.inboxTexts.length >= 2 ? current : null;
        },
        20_000,
      );
      scenario.pass(
        "AVISO-2-fila-encolada",
        secondRow.value.notifCount === 1 && secondRow.value.now - t1 < 10_000,
        `fila a +${secondRow.value.now - t1} ms; avisos=${secondRow.value.notifCount}`,
      );

      await browser.click("#inbox-notify");
      const off = await waitFor(
        "avisos: off",
        async () => {
          const current = await browser.snapshot();
          return current.notify === "avisos: off" ? current : null;
        },
        10_000,
      );
      scenario.pass("AVISO-2-toggle-off", off.value.notify === "avisos: off", off.value.notify);

      await sleep(13_000);
      const after = await browser.snapshot();
      scenario.pass(
        "AVISO-2-sin-aviso",
        after.notifCount === 1,
        `avisos después del cooldown: ${after.notifCount} (${after.notifs.map((row) => row.title).join(" | ")})`,
      );
      scenario.pass(
        "AVISO-2-fila-sigue",
        after.inboxTexts.length >= 2,
        `filas=${after.inboxTexts.length}`,
      );
      scenario.artifact(await browser.screenshot(`${scenario.id}-toggle-off`));
    },
  );
}

async function scenarioAvisoTres(scenario) {
  await withEnv(
    scenario,
    "aviso-3",
    { permission: "granted" },
    async ({ fixture, daemon, browser, serve }) => {
      fixture.freezeAndReceipt();
      await browser.navigate(serve.homeUrl());
      await enableAvisos(scenario, browser);
      daemon.newSession();
      const first = await waitFor(
        "primer aviso",
        async () => {
          const current = await browser.snapshot();
          return current.notifCount >= 1 ? current : null;
        },
        25_000,
      );
      const t1 = first.value.notifs[0].at;

      daemon.newSession();
      const queued = await waitFor(
        "fila encolada",
        async () => {
          const current = await browser.snapshot();
          return current.inboxTexts.length >= 2 ? current : null;
        },
        20_000,
      );
      scenario.pass(
        "AVISO-3-encolada",
        queued.value.notifCount === 1 && queued.value.now - t1 < 10_000,
        `fila a +${queued.value.now - t1} ms; avisos=${queued.value.notifCount}`,
      );

      // Acusar la fila 2 (comparte candidato con la fila 1: la bandeja queda
      // vacía, que es el efecto real del acuse).
      await browser.click("#inbox li:nth-child(2) button.inbox-ack");
      const emptied = await waitFor(
        "bandeja vacía tras acusar",
        async () => {
          const current = await browser.snapshot();
          return current.inboxTitle === "bandeja (0)" ? current : null;
        },
        15_000,
      );
      scenario.pass(
        "AVISO-3-dialogo",
        browser.dialogs.some((dialog) => /acusar/i.test(dialog.message)),
        browser.dialogs.map((dialog) => dialog.message.split("\n")[0]).join(" | ") || "sin diálogo",
      );
      scenario.pass(
        "AVISO-3-acuse-fila",
        fixture.ackExists(),
        `ack=${fixture.candidate}.ack.json presente=${fixture.ackExists()}`,
      );
      scenario.pass(
        "AVISO-3-bandeja-vacia",
        emptied.value.inboxTitle === "bandeja (0)",
        `inbox=${JSON.stringify(emptied.value.inboxTitle)}`,
      );

      await sleep(13_000);
      const after = await browser.snapshot();
      scenario.pass(
        "AVISO-3-sin-aviso",
        after.notifCount === 1,
        `avisos después del cooldown: ${after.notifCount}`,
      );
      scenario.artifact(await browser.screenshot(`${scenario.id}-acusada`));
    },
  );
}

async function scenarioAvisoCuatro(scenario) {
  await withEnv(
    scenario,
    "aviso-4",
    { permission: "granted" },
    async ({ fixture, daemon, browser, serve }) => {
      fixture.freezeAndReceipt();
      await browser.navigate(serve.homeUrl());
      await enableAvisos(scenario, browser);
      const sessionId = daemon.newSession();
      const first = await waitFor(
        "primer aviso",
        async () => {
          const current = await browser.snapshot();
          return current.notifCount >= 1 ? current : null;
        },
        25_000,
      );
      const t1 = first.value.notifs[0].at;

      await browser.click("#inbox li:nth-child(1) button.inbox-ack");
      await waitFor(
        "bandeja vacía",
        async () => {
          const current = await browser.snapshot();
          return current.inboxTitle === "bandeja (0)" ? current : null;
        },
        15_000,
      );
      scenario.pass(
        "AVISO-4-acuse",
        browser.dialogs.some((dialog) => /acusar/i.test(dialog.message)),
        browser.dialogs.map((dialog) => dialog.message.split("\n")[0]).join(" | ") || "sin diálogo",
      );
      // Que la página vea la fila ausente en un poll: el Set de vistas se poda.
      await sleep(6_500);

      // La misma sesión vuelve a bloquear: cambio nuevo, recibo y congelado.
      fixture.change("segundo cambio E2E");
      fixture.freezeAndReceipt();
      const back = await waitFor(
        "la misma fila vuelve",
        async () => {
          const current = await browser.snapshot();
          return current.inboxTitle === "bandeja (1)" ? current : null;
        },
        25_000,
      );
      scenario.pass(
        "AVISO-4-vuelve",
        back.value.inboxTexts.some((text) => text.includes("acuse")),
        `fila=${back.value.inboxTexts[0] || "ninguna"}`,
      );

      const second = await waitFor(
        "segundo aviso de la misma sesión",
        async () => {
          const current = await browser.snapshot();
          return current.notifCount >= 2 ? current : null;
        },
        25_000,
      );
      const t2 = second.value.notifs[1].at;
      scenario.pass(
        "AVISO-4-reavisa",
        second.value.notifCount === 2,
        `avisos=${second.value.notifCount}`,
      );
      scenario.pass(
        "AVISO-4-misma-sesion",
        second.value.inboxTexts.length === 1,
        `filas=${JSON.stringify(second.value.inboxTexts)} sesión=${sessionId}`,
      );
      scenario.pass("AVISO-4-desfase", t2 > t1, `primero=${t1} segundo=${t2}`);
      scenario.artifact(await browser.screenshot(`${scenario.id}-reaviso`));
    },
  );
}

async function scenarioAvisoCinco(scenario) {
  await withEnv(
    scenario,
    "aviso-5",
    { permission: "granted", proxy: true },
    async ({ fixture, daemon, proxy, browser, serve }) => {
      fixture.freezeAndReceipt();
      // Fila vieja: existe al cargar la página, con el toggle apagado, así que
      // su borde no se anuncia; sirve de "fila presente" durante la caída.
      daemon.newSession();
      await browser.navigate(serve.homeUrl());
      const initial = await waitFor(
        "fila vieja visible",
        async () => {
          const current = await browser.snapshot();
          return current.inboxTitle === "bandeja (1)" ? current : null;
        },
        20_000,
      );
      scenario.pass(
        "AVISO-5-previa",
        initial.value.notifCount === 0,
        `title=${JSON.stringify(initial.value.title)} avisos=${initial.value.notifCount}`,
      );

      await enableAvisos(scenario, browser);
      daemon.newSession();
      const beforeCut = await waitFor(
        "segundo aviso antes de la caída",
        async () => {
          const current = await browser.snapshot();
          return current.notifCount >= 1 && current.inboxTitle === "bandeja (2)" ? current : null;
        },
        25_000,
      );
      const titleBefore = beforeCut.value.title;
      const notifBefore = beforeCut.value.notifCount;

      proxy.pause();
      const down = await waitFor(
        "daemon no responde",
        async () => {
          const current = await browser.snapshot();
          return current.status === "daemon no responde" ? current : null;
        },
        25_000,
      );
      scenario.pass(
        "AVISO-5-caida",
        down.value.status === "daemon no responde",
        `status=${JSON.stringify(down.value.status)}`,
      );
      // Más de dos polls (5 s cada uno) con el daemon caído.
      await sleep(11_500);
      const during = await browser.snapshot();
      scenario.pass(
        "AVISO-5-titulo-estable",
        during.title === titleBefore,
        `antes=${JSON.stringify(titleBefore)} durante=${JSON.stringify(during.title)}`,
      );
      scenario.pass(
        "AVISO-5-sin-avisos",
        during.notifCount === notifBefore,
        `antes=${notifBefore} durante=${during.notifCount}`,
      );
      scenario.artifact(await browser.screenshot(`${scenario.id}-caido`));

      // Fila nueva nace con el daemon "caído" para serve, y el daemon real sigue
      // vivo (el proxy no toca sus PTY).
      daemon.newSession();
      proxy.resume();
      const back = await waitFor(
        "vuelve el daemon con tres filas",
        async () => {
          const current = await browser.snapshot();
          return current.inboxTitle === "bandeja (3)" && current.status === "" ? current : null;
        },
        30_000,
      );
      scenario.pass(
        "AVISO-5-vuelve",
        back.value.title === "(3) harpe · home",
        `title=${JSON.stringify(back.value.title)}`,
      );
      const after = await waitFor(
        "el aviso de la fila nueva",
        async () => {
          const current = await browser.snapshot();
          return current.notifCount > notifBefore ? current : null;
        },
        20_000,
      );
      scenario.pass(
        "AVISO-5-solo-nuevas",
        after.value.notifCount === notifBefore + 1,
        `antes=${notifBefore} después=${after.value.notifCount} filas=${after.value.inboxTexts.length}`,
      );
      await sleep(12_000);
      const settled = await browser.snapshot();
      scenario.pass(
        "AVISO-5-sin-repeticion",
        settled.notifCount === after.value.notifCount,
        `avisos=${settled.notifCount} filas=${settled.inboxTexts.length}`,
      );
      scenario.note(
        `avisos: ${settled.notifs.map((row) => `${row.at}:${row.title}`).join(" ; ")}`,
      );
      scenario.artifact(await browser.screenshot(`${scenario.id}-vuelta`));
    },
  );
}

async function scenarioPermisoSin(scenario) {
  await withEnv(
    scenario,
    "permiso-sin",
    { permission: "denied" },
    async ({ fixture, daemon, browser, serve }) => {
      fixture.freezeAndReceipt();
      await browser.navigate(serve.homeUrl());
      await browser.click("#inbox-notify");
      const denied = await waitFor(
        "avisos: sin permiso",
        async () => {
          const current = await browser.snapshot();
          return current.notify === "avisos: sin permiso" ? current : null;
        },
        10_000,
      );
      scenario.pass(
        "PERMISO-sin-etiqueta",
        denied.value.notify === "avisos: sin permiso",
        denied.value.notify,
      );

      daemon.newSession();
      await waitFor(
        "fila visible",
        async () => {
          const current = await browser.snapshot();
          return current.inboxTitle === "bandeja (1)" ? current : null;
        },
        20_000,
      );
      await sleep(12_000);
      const after = await browser.snapshot();
      scenario.pass(
        "PERMISO-sin-cero-avisos",
        after.notifCount === 0,
        `avisos=${after.notifCount}`,
      );
      scenario.artifact(await browser.screenshot(`${scenario.id}-sin-permiso`));
    },
  );
}

async function scenarioPermisoRevocar(scenario) {
  await withEnv(
    scenario,
    "permiso-revocar",
    { permission: "granted" },
    async ({ fixture, daemon, browser, serve }) => {
      fixture.freezeAndReceipt();
      await browser.navigate(serve.homeUrl());
      await enableAvisos(scenario, browser);
      daemon.newSession();
      await waitFor(
        "primer aviso",
        async () => {
          const current = await browser.snapshot();
          return current.notifCount >= 1 ? current : null;
        },
        25_000,
      );

      await browser.setPermission("denied", serve.origin());
      const revoked = await waitFor(
        "la etiqueta se corrige en el poll",
        async () => {
          const current = await browser.snapshot();
          return current.notify === "avisos: sin permiso" ? current : null;
        },
        15_000,
      );
      scenario.pass(
        "PERMISO-revocar-etiqueta",
        revoked.value.notify === "avisos: sin permiso",
        `notify=${JSON.stringify(revoked.value.notify)}`,
      );

      daemon.newSession();
      await waitFor(
        "segunda fila",
        async () => {
          const current = await browser.snapshot();
          return current.inboxTexts.length >= 2 ? current : null;
        },
        20_000,
      );
      await sleep(12_000);
      const after = await browser.snapshot();
      scenario.pass(
        "PERMISO-revocar-sin-avisos",
        after.notifCount === 1,
        `avisos=${after.notifCount}`,
      );
      scenario.artifact(await browser.screenshot(`${scenario.id}-revocado`));
    },
  );
}

async function scenarioEntorno(scenario) {
  const fixture = new Fixture("entorno");
  const daemon = new Daemon(fixture, path.join(OUT, "logs"), "entorno");
  const serve = new Serve(fixture, daemon.pipe, path.join(OUT, "logs"), "entorno");
  try {
    await daemon.start();
    await serve.start({ allowWrite: false });

    const health = await (
      await fetch(`${serve.origin()}/api/health`, {
        headers: { Authorization: `Bearer ${TOKEN}` },
      })
    ).json();
    scenario.pass("ENTORNO-health", health.ok === true, JSON.stringify(health));

    const served = Buffer.from(
      await (await fetch(`${serve.origin()}/home.js`, {
        headers: { Authorization: `Bearer ${TOKEN}` },
      })).arrayBuffer(),
    );
    const onDisk = fs.readFileSync(path.join(REPO, "crates", "harpe-tui", "src", "serve", "assets", "home.js"));
    scenario.pass(
      "ENTORNO-home-js",
      sha256(served) === sha256(onDisk),
      `servido=${sha256(served).slice(0, 16)} disco=${sha256(onDisk).slice(0, 16)}`,
    );

    const version = harpe(["--version"]).stdout.trim();
    scenario.pass(
      "ENTORNO-binario",
      fs.existsSync(HARPE) && version.length > 0,
      `${version} sha256=${sha256(fs.readFileSync(HARPE)).slice(0, 16)}…`,
    );
    scenario.note(`serve ${serve.origin()} · daemon ${daemon.pipe}`);
  } finally {
    try {
      serve.stop();
    } catch {
      // limpieza
    }
    try {
      daemon.stop();
    } catch {
      // limpieza
    }
    await sleep(300);
    fixture.cleanup(OPTIONS.keep);
  }
}

const SCENARIOS = [
  ["entorno", "Entorno y código bajo auditoría", scenarioEntorno],
  ["titulo-0", "Título con la bandeja vacía", scenarioTituloCero],
  ["titulo-1", "Título con un pendiente", scenarioTituloUno],
  ["titulo-10", "Título con diez pendientes y 390 px", scenarioTituloDiez390],
  ["aviso-1", "Dos bloqueos dentro del cooldown", scenarioAvisoUno],
  ["aviso-2", "Apagar avisos antes del cooldown", scenarioAvisoDos],
  ["aviso-3", "Acusar la fila encolada", scenarioAvisoTres],
  ["aviso-4", "La misma sesión vuelve a bloquear", scenarioAvisoCuatro],
  ["aviso-5", "Daemon caído y vuelta", scenarioAvisoCinco],
  ["permiso-sin", "Avisos sin permiso", scenarioPermisoSin],
  ["permiso-revocar", "Revocar permiso con la página abierta", scenarioPermisoRevocar],
];

function verdictOf(checks) {
  if (checks.some((check) => check.status === "BLOQUEADO")) return "BLOQUEADO";
  if (checks.some((check) => check.status === "FALLA")) return "FALLA";
  if (checks.some((check) => check.status === "INCONCLUSO")) return "INCONCLUSO";
  if (checks.length === 0) return "INCONCLUSO";
  return "PASA";
}

function writeResults(context, scenarios) {
  const all = scenarios.flatMap((scenario) => scenario.checks);
  const blocked = scenarios.some((scenario) => scenario.blocked);
  const anyFail = all.some((check) => check.status === "FALLA");
  const anyInconclusive = all.some((check) => check.status === "INCONCLUSO");
  const global = blocked
    ? "BLOQUEADO"
    : anyFail
      ? "FALLA"
      : anyInconclusive
        ? "INCONCLUSO"
        : "PASA";

  const lines = [];
  lines.push(`# E2E avisos de bandeja 0.27`);
  lines.push("");
  lines.push(`- Fecha: ${new Date().toISOString()}`);
  lines.push(`- Repo: \`${context.repo}\``);
  lines.push(`- Commit: \`${context.commit}\` (${context.commitSubject})`);
  if (context.pinned) {
    lines.push(
      `- Esperado (--commit): \`${context.expectedCommit}\`${
        context.commit === context.expectedCommit ? " (coincide)" : " — NO COINCIDE"
      }`,
    );
  } else {
    lines.push(`- Sin pin de commit: se registra el HEAD actual (\`${context.commit}\`)`);
  }
  lines.push(`- Binario: \`${context.binaryPath}\``);
  lines.push(`- sha256 del binario: \`${context.binarySha256}\``);
  lines.push(`- \`harpe --version\`: \`${context.binaryVersion}\``);
  lines.push(`- Navegador: ${context.browser}`);
  lines.push(`- Node: ${context.node}`);
  lines.push(`- Comando: \`node scripts/e2e-avisos-0.27.mjs\``);
  lines.push("");
  lines.push(`**Veredicto:** ${global}`);
  lines.push("");
  lines.push(`| Escenario | Caso | Resultado | Detalle |`);
  lines.push(`|---|---|---|---|`);
  for (const scenario of scenarios) {
    if (scenario.error) {
      lines.push(`| ${scenario.id} | error del escenario | FALLA | ${escapeCell(scenario.error)} |`);
    }
    for (const check of scenario.checks) {
      lines.push(
        `| ${scenario.id} | ${escapeCell(check.desc)} | ${check.status} | ${escapeCell(check.detail)} |`,
      );
    }
  }
  lines.push("");
  lines.push(`## Escenarios`);
  for (const scenario of scenarios) {
    lines.push("");
    lines.push(`### ${scenario.id} — ${scenario.title}`);
    lines.push(`- Duración: ${scenario.durationMs} ms`);
    lines.push(`- Resultado: ${verdictOf(scenario.checks)}`);
    if (scenario.notes.length) {
      for (const note of scenario.notes) lines.push(`- ${note}`);
    }
    if (scenario.artifacts.length) {
      lines.push(`- Capturas: ${scenario.artifacts.map((file) => `\`${file}\``).join(", ")}`);
    }
  }
  fs.writeFileSync(path.join(OUT, "RESULTADOS.md"), `${lines.join("\n")}\n`);
  return global;
}

function escapeCell(text) {
  return String(text ?? "").replaceAll("|", "\\|").replaceAll("\n", " ");
}

async function main() {
  fs.mkdirSync(path.join(OUT, "logs"), { recursive: true });
  fs.writeFileSync(COMMANDS_LOG, "");

  const commit = run("git", ["rev-parse", "HEAD"], { cwd: REPO }).stdout.trim();
  const commitSubject = run("git", ["log", "-1", "--format=%s"], { cwd: REPO }).stdout.trim();
  const binaryVersion = fs.existsSync(HARPE) ? run(HARPE, ["--version"], { quiet: true }).stdout.trim() : "(no existe)";
  const binarySha256 = fs.existsSync(HARPE) ? sha256(fs.readFileSync(HARPE)) : "";
  const edge = EDGE;
  const context = {
    repo: REPO,
    commit,
    commitSubject,
    expectedCommit: EXPECTED_COMMIT || commit,
    pinned: Boolean(EXPECTED_COMMIT),
    binaryPath: HARPE,
    binarySha256,
    binaryVersion,
    node: process.version,
    browser: edge ? path.basename(edge) : "(sin navegador)",
  };

  const contextHeader = [
    `E2E avisos de bandeja 0.27`,
    `repo=${REPO}`,
    `commit=${commit}${EXPECTED_COMMIT ? ` (aprobado ${EXPECTED_COMMIT})` : " (sin pin)"}`,
    `binario=${HARPE}`,
    `binario sha256=${binarySha256}`,
    `version=${binaryVersion}`,
    `browser=${context.browser}`,
    `node=${process.version}`,
    `evidencia=${OUT}`,
  ];
  fs.writeFileSync(path.join(OUT, "contexto.txt"), `${contextHeader.join("\n")}\n`);

  if (!fs.existsSync(HARPE)) {
    throw new Blocked(`no existe el binario ${HARPE}; corré \`cargo build --release\``);
  }
  if (!edge) throw new Blocked("no hay Edge/Chrome instalado: no se puede probar avisos con permiso");
  if (EXPECTED_COMMIT && commit !== EXPECTED_COMMIT) {
    throw new Blocked(
      `el checkout está en ${commit}, no en ${EXPECTED_COMMIT}: no se prueba un código distinto al aprobado`,
    );
  }

  const scenarios = [];
  let blocked = false;
  for (const [id, title, body] of SCENARIOS) {
    if (blocked) break;
    if (ONLY && !ONLY.test(id)) continue;
    const scenario = new Scenario(id, title);
    const started = Date.now();
    console.log(`\n▶ ${id} — ${title}`);
    try {
      await body(scenario);
    } catch (error) {
      if (error instanceof Blocked) {
        scenario.blocked = true;
        scenario.error = error.message;
        scenario.check("entorno disponible", "BLOQUEADO", error.message);
        blocked = true;
        console.error(`  ⛔ ${error.message}`);
      } else {
        scenario.error = error instanceof TimeoutError ? `timeout: ${error.message}` : String(error.message || error);
        scenario.check("ejecución completa", "FALLA", scenario.error);
        console.error(`  ✖ ${scenario.error}`);
      }
    }
    scenario.durationMs = Date.now() - started;
    scenario.verdict = verdictOf(scenario.checks);
    scenarios.push(scenario);
    const passed = scenario.checks.filter((check) => check.status === "PASA").length;
    console.log(`  ${scenario.verdict}: ${passed}/${scenario.checks.length} checks`);
  }

  const global = writeResults(context, scenarios);
  fs.writeFileSync(
    path.join(OUT, "evidence.json"),
    JSON.stringify(
      {
        schema: "harpe-e2e-avisos/v1",
        context,
        finished_at: new Date().toISOString(),
        verdict: global,
        scenarios,
      },
      null,
      2,
    ),
  );
  console.log(`\nVeredicto: ${global}`);
  console.log(`Evidencia: ${OUT}`);
  if (global === "PASA") process.exitCode = 0;
  else if (global === "BLOQUEADO") process.exitCode = 2;
  else process.exitCode = 1; // FALLA o INCONCLUSO
}

main().catch((error) => {
  console.error(`\nBLOQUEADO: ${error.message}`);
  try {
    fs.mkdirSync(OUT, { recursive: true });
    fs.writeFileSync(
      path.join(OUT, "BLOCKED.md"),
      `# Bloqueado\n\n${error.message}\n\nFecha: ${new Date().toISOString()}\n`,
    );
  } catch {
    // sin evidencia
  }
  process.exitCode = 2;
});
