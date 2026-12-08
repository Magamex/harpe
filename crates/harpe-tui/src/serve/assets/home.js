"use strict";

// Unified cockpit: composition over the existing APIs. One terminal, one
// WebSocket (HarpeTerminal reconnects by closing the previous socket), and
// every other panel is read-only.

const boot = readBoot();
const caps = boot.capabilities || { input: false, resize: false, start: false, write: false };
const STORE_KEY = "harpe.home.v1";
const params = new URLSearchParams(window.location.search);

const app = document.getElementById("app");
const banner = document.getElementById("banner");
const statusEl = document.getElementById("status");
const treeEl = document.getElementById("tree");
const sessionsEl = document.getElementById("sessions");
const sessionsEmpty = document.getElementById("sessions-empty");
const botsEl = document.getElementById("bots-list");
const botsEmpty = document.getElementById("bots-empty");
const botsNote = document.getElementById("bots-note");
const termEl = document.getElementById("term");
const termStatus = document.getElementById("terminal-status");
const termBanner = document.getElementById("terminal-banner");
const termEmpty = document.getElementById("terminal-empty");
const sessionLabel = document.getElementById("session-label");
const evidenceEl = document.getElementById("evidence");
const evidenceEmpty = document.getElementById("evidence-empty");
const diffEl = document.getElementById("diff");
const inboxEl = document.getElementById("inbox");
const inboxEmpty = document.getElementById("inbox-empty");
const fileView = document.getElementById("file-view");
const fileTitle = document.getElementById("file-title");
const fileLines = document.getElementById("file-lines");
const toggleRight = document.getElementById("toggle-right");

let store = loadStore();
let sessions = [];
let current = null;
let terminal = null;
let tick = 0;
let projects = [];

function readBoot() {
  try {
    return JSON.parse(document.getElementById("home-boot").textContent || "{}");
  } catch (_) {
    return {};
  }
}

function el(tag, text, className) {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  if (className) node.className = className;
  return node;
}

function setBanner(text, bad) {
  banner.hidden = !text;
  banner.textContent = text || "";
  banner.classList.toggle("bad", Boolean(bad));
}

function setStatus(text) {
  statusEl.textContent = text || "";
}

function loadStore() {
  try {
    const value = JSON.parse(localStorage.getItem(STORE_KEY) || "null");
    if (value && value.schema === "harpe.home.v1") {
      return {
        schema: "harpe.home.v1",
        session: value.session || null,
        project: value.project || null,
        right: value.right !== false,
        tab: value.tab || "left",
      };
    }
  } catch (_) {
    // A broken store starts from the defaults.
  }
  return { schema: "harpe.home.v1", session: null, project: null, right: true, tab: "left" };
}

function saveStore() {
  try {
    localStorage.setItem(STORE_KEY, JSON.stringify(store));
  } catch (_) {
    // Private mode without storage: the page still works.
  }
}

async function getJSON(url, options) {
  const response = await fetch(url, { credentials: "same-origin", ...options });
  if (response.status === 401) throw new Error("sin token: abrí la URL impresa");
  const data = await response.json().catch(() => ({}));
  if (!response.ok) throw new Error(data.detail || data.error || `HTTP ${response.status}`);
  return data;
}

function flattenSessions(state) {
  const out = [];
  (state.workspaces || []).forEach((workspace) => {
    (workspace.tabs || []).forEach((tab) => {
      (tab.sessions || []).forEach((session) => out.push(session));
    });
  });
  (state.loose || []).forEach((session) => out.push(session));
  return out;
}

function ensureTerminal() {
  if (terminal) return terminal;
  terminal = new window.HarpeTerminal({
    container: termEl,
    session: "",
    allowInput: caps.input,
    allowResize: caps.resize,
    onStatus: (text) => {
      termStatus.textContent = text;
    },
    onBanner: (text) => {
      termBanner.hidden = !text;
      termBanner.textContent = text || "";
    },
  });
  if (!caps.input) terminal.setReadOnly(true);
  return terminal;
}

function selectSession(id) {
  const next = id || null;
  current = next;
  const info = sessions.find((session) => session.id === current);
  sessionLabel.textContent = info ? `${info.label} · ${info.id8}` : "sin sesión";
  termEmpty.hidden = Boolean(current);
  if (current) {
    ensureTerminal().setSession(current);
    store.session = current;
  } else {
    if (terminal) terminal.detach();
    store.session = null;
  }
  saveStore();
  renderSessions();
  renderDiff();
}

function chooseSession() {
  const live = sessions.filter((session) => session.alive);
  const requested = params.get("session");
  const stored = store.session;
  if (requested) {
    const hit = live.find((session) => session.id === requested);
    if (hit) return hit.id;
    const fallback = live[0] || null;
    setBanner(
      fallback
        ? "la sesión pedida no está viva; abriendo otra"
        : "la sesión pedida no está viva",
      true,
    );
    return fallback ? fallback.id : null;
  }
  if (stored) {
    const hit = live.find((session) => session.id === stored);
    if (hit) return hit.id;
  }
  if (boot.session) {
    const hit = live.find((session) => session.id === boot.session);
    if (hit) return hit.id;
  }
  return live[0] ? live[0].id : null;
}

function renderSessions() {
  sessionsEl.textContent = "";
  sessionsEmpty.hidden = sessions.length > 0;
  sessions.forEach((session) => {
    const item = el("li");
    const button = el("button", undefined, session.id === current ? "active" : "");
    button.type = "button";
    const marks = [];
    marks.push(session.label || session.id8 || session.id);
    marks.push(session.state || "?");
    if (session.needs_decision) marks.push("decidir");
    button.textContent = marks.join(" · ");
    button.setAttribute("aria-label", `abrir sesión ${session.id8 || session.id}`);
    button.addEventListener("click", () => selectSession(session.id));
    item.appendChild(button);
    sessionsEl.appendChild(item);
  });
}

async function loadState() {
  try {
    const data = await getJSON("/api/state");
    // 0177: the list is live sessions; closed ones are not offered.
    sessions = flattenSessions(data).filter((session) => session.alive);
    sessionsEmpty.hidden = sessions.length > 0;
    renderSessions();
    renderDiff();
    renderInbox(data);
    setStatus(data.daemon && data.daemon.ok === false ? "daemon no responde" : "");
  } catch (error) {
    sessions = [];
    sessionsEmpty.hidden = false;
    renderSessions();
    renderDiff();
    setStatus(error.message);
  }
}

async function loadBots() {
  try {
    const data = await getJSON("/api/bots");
    const bots = data.bots || [];
    botsEl.textContent = "";
    botsEmpty.hidden = bots.length > 0;
    botsNote.hidden = caps.start;
    bots.forEach((bot) => {
      const item = el("li");
      item.appendChild(el("span", `${bot.id} · ${bot.name} · ${bot.role}`));
      const button = el("button", "iniciar");
      button.type = "button";
      button.disabled = !caps.start;
      button.setAttribute("aria-label", `iniciar bot ${bot.id}`);
      button.addEventListener("click", () => startBot(bot.id, button));
      item.appendChild(button);
      botsEl.appendChild(item);
    });
  } catch (error) {
    botsEl.textContent = "";
    botsEmpty.hidden = false;
    botsNote.hidden = caps.start;
    setStatus(error.message);
  }
}

async function startBot(id, button) {
  if (!caps.start) return;
  button.disabled = true;
  try {
    await getJSON(`/api/bots/${encodeURIComponent(id)}/start`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: "{}",
    });
    setBanner(`bot iniciado: ${id}`, false);
  } catch (error) {
    setBanner(`no se inició: ${error.message}`, true);
  }
  button.disabled = !caps.start;
  window.setTimeout(poll, 600);
}

function childList(item) {
  let list = item.querySelector("ul");
  if (!list) {
    list = el("ul");
    item.appendChild(list);
  }
  return list;
}

async function loadProjects() {
  try {
    const data = await getJSON("/api/projects");
    projects = data.projects || [];
    treeEl.textContent = "";
    const list = el("ul");
    projects.forEach((project) => {
      const item = el("li");
      const button = el("button", project.name, "dir");
      button.type = "button";
      button.title = project.root;
      button.addEventListener("click", async () => {
        const open = button.classList.toggle("open");
        const sub = childList(item);
        sub.hidden = !open;
        store.project = open ? project.id : null;
        saveStore();
        if (open && !sub.childElementCount) await loadDir(project, "", sub);
      });
      item.appendChild(button);
      list.appendChild(item);
    });
    if (!projects.length) list.appendChild(el("li", "sin proyectos", "empty"));
    treeEl.appendChild(list);
  } catch (error) {
    treeEl.textContent = "";
    treeEl.appendChild(el("p", error.message, "empty"));
  }
}

async function loadDir(project, path, list) {
  list.textContent = "";
  try {
    const query = `project=${encodeURIComponent(project.id)}&path=${encodeURIComponent(path)}`;
    const data = await getJSON(`/api/files?${query}`);
    renderEntries(project, data.entries || [], list);
  } catch (error) {
    list.appendChild(el("li", error.message, "empty"));
  }
}

function renderEntries(project, entries, list) {
  list.textContent = "";
  entries.forEach((entry) => {
    const item = el("li");
    const button = el("button", entry.name, entry.dir ? "dir" : "file");
    button.type = "button";
    if (entry.dir) {
      button.addEventListener("click", async () => {
        const open = button.classList.toggle("open");
        const sub = childList(item);
        sub.hidden = !open;
        if (open && !sub.childElementCount) await loadDir(project, entry.path, sub);
      });
    } else {
      button.addEventListener("click", () => openFile(project, entry.path));
    }
    item.appendChild(button);
    list.appendChild(item);
  });
  if (!entries.length) list.appendChild(el("li", "vacío", "empty"));
}

async function openFile(project, path) {
  fileTitle.textContent = path;
  fileLines.textContent = "";
  fileView.hidden = false;
  try {
    const query = `project=${encodeURIComponent(project.id)}&path=${encodeURIComponent(path)}`;
    const data = await getJSON(`/api/file?${query}`);
    if (data.binary) {
      fileLines.appendChild(el("div", `binario · ${data.size} bytes`, "empty"));
      return;
    }
    const lines = (data.content || "").split("\n");
    if (lines.length && lines[lines.length - 1] === "") lines.pop();
    lines.forEach((line, index) => {
      const row = el("div", undefined, "line");
      row.appendChild(el("span", String(index + 1), "num"));
      row.appendChild(el("span", line, "text"));
      fileLines.appendChild(row);
    });
    if (!lines.length) fileLines.appendChild(el("div", "(vacío)", "empty"));
  } catch (error) {
    fileLines.appendChild(el("div", error.message, "empty"));
  }
}

async function loadEvidence() {
  try {
    const data = await getJSON("/api/browser");
    const rows = data.evidence || [];
    evidenceEl.textContent = "";
    evidenceEmpty.hidden = rows.length > 0;
    rows.slice(0, 8).forEach((row) => {
      const item = el("li");
      const where = row.host || row.title || row.file || "?";
      item.appendChild(el("span", `${row.ok ? "ok" : "fallo"} · ${where}`));
      evidenceEl.appendChild(item);
    });
  } catch (_) {
    evidenceEl.textContent = "";
    evidenceEmpty.hidden = false;
  }
}

function renderDiff() {
  const info = sessions.find((session) => session.id === current);
  const diff = info && info.diff;
  diffEl.textContent = "";
  if (!diff) {
    diffEl.textContent = "sin diff";
    diffEl.className = "empty";
    return;
  }
  diffEl.className = "";
  if (!diff.available) {
    diffEl.textContent = diff.error || "no disponible";
    return;
  }
  const parts = [`${diff.files} archivos`, `+${diff.added}`, `−${diff.removed}`];
  if (diff.untracked) parts.push(`${diff.untracked} sin trackear`);
  diffEl.textContent = parts.join(" · ");
}

function renderInbox(state) {
  const rows = state.inbox || [];
  inboxEl.textContent = "";
  inboxEmpty.hidden = rows.length > 0;
  rows.slice(0, 6).forEach((row) => {
    const item = el("li");
    const reasons = (row.reasons || []).join(", ");
    item.appendChild(el("span", `${row.label || row.id8 || "?"}${reasons ? ` · ${reasons}` : ""}`));
    inboxEl.appendChild(item);
  });
}

function applyLayout() {
  app.classList.toggle("right-hidden", !store.right);
  toggleRight.setAttribute("aria-expanded", String(Boolean(store.right)));
  app.dataset.tab = store.tab || "left";
  document.querySelectorAll("#tabs button").forEach((button) => {
    button.classList.toggle("active", button.dataset.tab === app.dataset.tab);
  });
}

function setTab(tab) {
  app.dataset.tab = tab;
  store.tab = tab;
  saveStore();
  document.querySelectorAll("#tabs button").forEach((button) => {
    button.classList.toggle("active", button.dataset.tab === tab);
  });
  if (terminal) terminal.applyFit(true);
}

async function poll() {
  await loadState();
  const live = sessions.find((session) => session.alive);
  if (current && !sessions.some((session) => session.id === current && session.alive)) {
    setBanner("la sesión se cerró; abriendo la primera viva", true);
    selectSession(live ? live.id : null);
  } else if (!current && live) {
    selectSession(live.id);
  }
  tick += 1;
  if (tick % 2 === 0) await loadEvidence();
}

function bind() {
  document.getElementById("file-close").addEventListener("click", () => {
    fileView.hidden = true;
  });
  fileView.addEventListener("click", (event) => {
    if (event.target === fileView) fileView.hidden = true;
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && !fileView.hidden) fileView.hidden = true;
  });
  toggleRight.addEventListener("click", () => {
    if (window.matchMedia("(max-width: 720px)").matches) {
      setTab("right");
      return;
    }
    store.right = app.classList.contains("right-hidden");
    saveStore();
    applyLayout();
    if (terminal) terminal.applyFit(true);
  });
  document.querySelectorAll("#tabs button").forEach((button) => {
    button.addEventListener("click", () => setTab(button.dataset.tab));
  });
}

async function init() {
  applyLayout();
  if (!caps.input) {
    termBanner.hidden = false;
    termBanner.textContent = "sólo lectura · reiniciá con --allow-input";
  }
  bind();
  await Promise.all([loadProjects(), loadBots(), loadEvidence()]);
  await loadState();
  const chosen = chooseSession();
  if (chosen) {
    selectSession(chosen);
    if (store.project) {
      const project = projects.find((entry) => entry.id === store.project);
      if (project) {
        const item = [...treeEl.querySelectorAll("li")].find((node) => {
          const button = node.querySelector("button.dir");
          return button && button.textContent === project.name;
        });
        const button = item && item.querySelector("button.dir");
        if (button) button.click();
      }
    }
  } else {
    selectSession(null);
    termEmpty.hidden = false;
  }
  window.setInterval(poll, 5000);
}

init();
