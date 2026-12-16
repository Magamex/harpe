"use strict";

// Unified cockpit over the existing APIs: projects, sessions, bots, up to
// three internal tabs with a single live WebSocket, evidence and a file
// viewer. Creating and closing sessions is the only write, gated by
// `--allow-start` on the server; the web never sends a command.

const boot = readBoot();
const caps = boot.capabilities || { input: false, resize: false, start: false, write: false };
// The page dispatches and paints the help from the same server table.
const shortcuts = Array.isArray(boot.shortcuts) ? boot.shortcuts : [];
const shortcutActions = new Map(shortcuts.map((row) => [row.key, row.action]));
const STORE_KEY = "harpe.home.v1";
const MAX_TABS = 3;
const params = new URLSearchParams(window.location.search);

const app = document.getElementById("app");
const banner = document.getElementById("banner");
const statusEl = document.getElementById("status");
const treeEl = document.getElementById("tree");
const sessionsEl = document.getElementById("sessions");
const reopenEl = document.getElementById("reopen");
const reopenEmpty = document.getElementById("reopen-empty");
const sessionsEmpty = document.getElementById("sessions-empty");
const botsEl = document.getElementById("bots-list");
const botsEmpty = document.getElementById("bots-empty");
const botsNote = document.getElementById("bots-note");
const termEl = document.getElementById("term");
const termStatus = document.getElementById("terminal-status");
const termBanner = document.getElementById("terminal-banner");
const termEmpty = document.getElementById("terminal-empty");
const sessionLabel = document.getElementById("session-label");
const tabsList = document.getElementById("tabs-list");
const newButton = document.getElementById("new-session");
const closeButton = document.getElementById("close-session");
const newMenu = document.getElementById("new-menu");
const newShells = document.getElementById("new-shells");
const newBots = document.getElementById("new-bots");
const evidenceEl = document.getElementById("evidence");
const evidenceEmpty = document.getElementById("evidence-empty");
const diffSummary = document.getElementById("diff-summary");
const diffView = document.getElementById("diff-view");
const searchInput = document.getElementById("search-input");
const searchResults = document.getElementById("search-results");
const searchScope = document.getElementById("search-scope");
const receiptsEl = document.getElementById("receipts");
const receiptsEmpty = document.getElementById("receipts-empty");
const receiptsReload = document.getElementById("receipts-reload");
const githubPulls = document.getElementById("github-pulls");
const githubIssues = document.getElementById("github-issues");
const githubScope = document.getElementById("github-scope");
const githubListsEmpty = document.getElementById("github-lists-empty");
const githubListsNote = document.getElementById("github-lists-note");
const receiptView = document.getElementById("receipt-view");
const receiptTitle = document.getElementById("receipt-title");
const receiptBody = document.getElementById("receipt-body");
const receiptClose = document.getElementById("receipt-close");
const pullView = document.getElementById("pull-view");
const pullTitle = document.getElementById("pull-title");
const pullBody = document.getElementById("pull-body");
const pullClose = document.getElementById("pull-close");
const issueView = document.getElementById("issue-view");
const issueTitle = document.getElementById("issue-title");
const issueBody = document.getElementById("issue-body");
const issueClose = document.getElementById("issue-close");
const notifyButton = document.getElementById("inbox-notify");
const inboxEl = document.getElementById("inbox");
const inboxEmpty = document.getElementById("inbox-empty");
const inboxTitle = document.getElementById("inbox-title");
const tasksEl = document.getElementById("tasks");
const tasksEmpty = document.getElementById("tasks-empty");
const tasksHint = document.getElementById("tasks-hint");
const tasksCount = document.getElementById("tasks-count");
const tasksFilter = document.getElementById("tasks-filter");
const fileView = document.getElementById("file-view");
const fileTitle = document.getElementById("file-title");
const fileLines = document.getElementById("file-lines");
const fileCopy = document.getElementById("file-copy");
const helpView = document.getElementById("help-view");
const helpKeys = document.getElementById("help-keys");
const helpClose = document.getElementById("help-close");
const toggleRight = document.getElementById("toggle-right");
const projectsGit = document.getElementById("projects-git");
const projectsGithub = document.getElementById("projects-github");
const projectsGitSep = document.getElementById("projects-git-sep");
const githubNote = document.getElementById("github-note");
const gitNote = document.getElementById("git-note");

let store = loadStore();
let sessions = [];
let tabs = [];
let current = null;
let terminal = null;
let tick = 0;
let projects = [];
let taskRows = [];
let gitRows = new Map();
let fileContext = null;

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

/// The status line clears on every poll; a manual refresh stamp survives one
/// poll cycle so a person can see that `r` did something.
let statusStamp = 0;

function setStatus(text) {
  const current = statusEl.textContent || "";
  if (
    !text &&
    current.startsWith("actualizado") &&
    Date.now() - statusStamp < 6000
  ) {
    return;
  }
  statusEl.textContent = text || "";
  if ((text || "").startsWith("actualizado")) statusStamp = Date.now();
}

function loadStore() {
  let value = null;
  try {
    value = JSON.parse(localStorage.getItem(STORE_KEY) || "null");
  } catch (_) {
    value = null;
  }
  if (!value || value.schema !== "harpe.home.v1") {
    return { schema: "harpe.home.v1", tabs: [], active: null, project: null, right: true, tab: "left", tasks: "abiertas", notify: false };
  }
  // 0.13 stored a single `session`; migrate it to a tab.
  const tabs = Array.isArray(value.tabs)
    ? value.tabs.filter((id) => typeof id === "string")
    : value.session
      ? [value.session]
      : [];
  return {
    schema: "harpe.home.v1",
    tabs,
    active: typeof value.active === "string" ? value.active : value.session || null,
    project: value.project || null,
    right: value.right !== false,
    tab: value.tab || "left",
    tasks:
      value.tasks === "cerradas" || value.tasks === "todas"
        ? value.tasks
        : "abiertas",
    notify: value.notify === true,
  };
}

function saveStore() {
  try {
    store.tabs = tabs;
    store.active = current;
    localStorage.setItem(STORE_KEY, JSON.stringify(store));
  } catch (_) {
    // Private mode without storage: the page still works.
  }
}

async function getJSON(url, options) {
  const response = await fetch(url, { credentials: "same-origin", ...options });
  if (response.status === 401) throw new Error("sin token: abrí la URL impresa");
  const data = await response.json().catch(() => ({}));
  if (!response.ok) {
    const error = new Error(data.detail || data.error || `HTTP ${response.status}`);
    error.status = response.status;
    throw error;
  }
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

/// Activates one tab: a live session attaches (closing the previous socket
/// first); a closed one detaches and never reconnects.
function activateTab(id) {
  current = id && tabs.includes(id) ? id : null;
  const info = sessions.find((session) => session.id === current);
  const alive = Boolean(info && info.alive);
  sessionLabel.textContent = info
    ? [
        sessionName(info),
        ...(info.label && info.label !== sessionName(info) ? [info.label] : []),
        projectLabel(info),
        info.id8,
      ].join(" · ")
    : "sin sesión";
  termEmpty.hidden = Boolean(current);
  if (current && alive) {
    ensureTerminal().setSession(current);
    setBanner("", false);
  } else {
    if (terminal) terminal.detach();
    if (current) setBanner("sesión cerrada · quitá la pestaña o abrí otra", true);
    else setBanner("", false);
  }
  saveStore();
  renderTabs();
  renderSessions();
  renderDiff();
}

function addTab(id) {
  if (!id) return false;
  if (tabs.includes(id)) {
    activateTab(id);
    return true;
  }
  if (tabs.length >= MAX_TABS) {
    setBanner("3 pestañas: cerrá una para verla", true);
    return false;
  }
  tabs.push(id);
  activateTab(id);
  return true;
}

function removeTab(id) {
  tabs = tabs.filter((tab) => tab !== id);
  const next = current === id ? tabs[tabs.length - 1] || null : current;
  current = null;
  activateTab(next);
}

function renderTabs() {
  tabsList.textContent = "";
  tabs.forEach((id) => {
    const info = sessions.find((session) => session.id === id);
    const fallback = id.slice(0, 8);
    const name = info
      ? `${sessionName(info)} · ${info.id8} · ${projectLabel(info)}`
      : fallback;
    const item = el("span", undefined, id === current ? "tab active" : "tab");
    const open = el("button", info && info.alive ? name : `${name} · cerrada`, "tab-open");
    open.type = "button";
    open.setAttribute("aria-label", `abrir pestaña ${name}`);
    open.addEventListener("click", () => activateTab(id));
    item.appendChild(open);
    const close = el("button", "×", "tab-close");
    close.type = "button";
    close.setAttribute("aria-label", `quitar pestaña ${name}`);
    close.addEventListener("click", () => removeTab(id));
    item.appendChild(close);
    tabsList.appendChild(item);
  });
  newButton.disabled = !caps.start;
  const active = sessions.find((session) => session.id === current);
  closeButton.disabled = !caps.start || !active || !active.alive;
}

/// `at` is an epoch in milliseconds from the daemon: the tooltip says how long
/// ago the program declared the status. Under a minute it says seconds
/// (`hace 0s`, `hace 45s`): `hace 0m` would say nothing.
function declaredAge(at) {
  const ms = Math.max(0, Number(at) || 0);
  const elapsed = Math.max(0, Date.now() - ms);
  if (elapsed < 60_000) return `${Math.floor(elapsed / 1000)}s`;
  return `${Math.floor(elapsed / 60_000)}m`;
}

/// Tooltip of a declared status: state, kind, message and age. The text is set
/// through `textContent`/`title`, never as HTML.
function declaredTitle(declared) {
  const parts = [`declarado: ${declared.state}`];
  if (declared.kind) parts.push(declared.kind);
  if (declared.msg) parts.push(declared.msg);
  if (declared.at !== undefined && declared.at !== null) {
    parts.push(`hace ${declaredAge(declared.at)}`);
  }
  return parts.join(" · ");
}

function renderSessions() {
  sessionsEl.textContent = "";
  sessionsEmpty.hidden = sessions.length > 0;
  sessions.forEach((session) => {
    const item = el("li");
    const button = el("button", undefined, session.id === current ? "active" : "");
    button.type = "button";
    const marks = [];
    marks.push(sessionName(session));
    marks.push(session.state || "?");
    if (session.declared) marks.push("declarado");
    marks.push(projectLabel(session));
    if (session.needs_decision) marks.push("decidir");
    button.textContent = marks.join(" · ");
    if (session.declared) {
      button.title = declaredTitle(session.declared);
    }
    button.setAttribute("aria-label", `abrir sesión ${session.id8 || session.id}`);
    button.addEventListener("click", () => addTab(session.id));
    item.appendChild(button);
    sessionsEl.appendChild(item);
  });
}

/// One row per saved session: title, tooltip with cwd and command, and a
/// button disabled without `--allow-start` or when the cwd is gone.
function renderReopen(entries) {
  reopenEl.textContent = "";
  reopenEmpty.hidden = entries.length > 0;
  entries.forEach((entry) => {
    const item = el("li");
    const button = el("button", entry.title || entry.command.join(" "), "");
    button.type = "button";
    const parts = [entry.cwd, entry.command.join(" ")];
    if (entry.reason) parts.push(entry.reason);
    if (!caps.start) parts.push("requiere --allow-start");
    button.title = parts.join(" · ");
    button.disabled = !caps.start || !entry.reopenable;
    button.addEventListener("click", () => reopenSession(entry.id));
    item.appendChild(button);
    reopenEl.appendChild(item);
  });
}

async function loadReopen() {
  try {
    const data = await getJSON("/api/reopen");
    renderReopen(data.entries || []);
  } catch (_) {
    reopenEmpty.hidden = false;
  }
}

/// The page sends only the entry id: command, cwd and title come from the
/// sidecar on the server.
async function reopenSession(id) {
  try {
    const data = await getJSON("/api/sessions", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ kind: "reopen", entry: id }),
    });
    await loadState();
    addTab(data.id);
  } catch (error) {
    if (error.status === 403) setBanner("requiere --allow-start", true);
    else setBanner(error.message, true);
  }
}
async function loadState() {
  try {
    const data = await getJSON("/api/state");
    sessions = flattenSessions(data).filter((session) => session.alive);
    sessionsEmpty.hidden = sessions.length > 0;
    renderSessions();
    renderTabs();
    renderDiff();
    renderInbox(data);
    renderTasks(data);
    setStatus(data.daemon && data.daemon.ok === false ? "daemon no responde" : "");
  } catch (error) {
    sessions = [];
    sessionsEmpty.hidden = false;
    renderSessions();
    renderTabs();
    renderDiff();
    renderTasks({ tasks: [] });
    setStatus(error.message);
  }
}

async function loadBots() {
  try {
    const data = await getJSON("/api/bots");
    const bots = data.bots || [];
    botsEl.textContent = "";
    newBots.textContent = "";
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

      const entry = el("button", `bot: ${bot.name || bot.id}`);
      entry.type = "button";
      entry.disabled = !caps.start;
      entry.addEventListener("click", () => createSession("bot", bot.id));
      newBots.appendChild(entry);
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
    const data = await getJSON(`/api/bots/${encodeURIComponent(id)}/start`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: "{}",
    });
    await loadState();
    if (data.id) addTab(data.id);
    setBanner(`bot iniciado: ${id}`, false);
  } catch (error) {
    setBanner(`no se inició: ${error.message}`, true);
  }
  button.disabled = !caps.start;
}

async function createSession(kind, botId, projectId) {
  if (!caps.start) return;
  closeMenu();
  try {
    const body = kind === "bot" ? { kind, id: botId } : { kind };
    if (kind === "shell" && projectId) body.project = projectId;
    const data = await getJSON("/api/sessions", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    });
    await loadState();
    if (data.id) addTab(data.id);
  } catch (error) {
    setBanner(`no se creó: ${error.message}`, true);
  }
}

async function closeActive() {
  if (!caps.start || !current) return;
  const info = sessions.find((session) => session.id === current);
  const label = info ? info.label : current.slice(0, 8);
  if (!window.confirm(`¿cerrar ${label}?`)) return;
  try {
    await getJSON(`/api/sessions/${encodeURIComponent(current)}/close`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: "{}",
    });
    if (terminal) terminal.detach();
    setBanner("sesión cerrada", false);
  } catch (error) {
    setBanner(`no se cerró: ${error.message}`, true);
  }
  await loadState();
}

/// One line of git state for a project, or empty when there is nothing to say
/// (`no repo` stays quiet; `sin git` and `sin dato` are shown).
function formatGit(row) {
  if (!row) return "";
  const error = row.error || null;
  if (error === "no repo") return "";
  if (error === "sin git") return "sin git";
  if (error) return "sin dato";
  const branch = row.branch || "detached";
  const parts = [branch];
  if (row.dirty) {
    const count = row.truncated ? `${row.changed}+` : `${row.changed}`;
    parts.push(`${count} ${row.changed === 1 && !row.truncated ? "cambio" : "cambios"}`);
  } else {
    parts.push("limpio");
  }
  const distance = [];
  if (row.ahead) distance.push(`↑${row.ahead}`);
  if (row.behind) distance.push(`↓${row.behind}`);
  if (distance.length) parts.push(distance.join(" "));
  return parts.join(" · ");
}

function gitTitle(row) {
  if (!row || row.error) return "";
  const words = [];
  if (row.ahead) words.push(`${row.ahead} por delante`);
  if (row.behind) words.push(`${row.behind} por detrás`);
  return words.join(", ");
}

/// Paints the git line inside each project button and repeats the active one in
/// the column header. It never re-renders the tree, so open folders stay open.
function applyGit() {
  treeEl.querySelectorAll("button[data-project]").forEach((button) => {
    const id = button.dataset.project;
    const row = gitRows.get(id);
    let span = button.querySelector(".git");
    const text = formatGit(row);
    if (!text) {
      if (span) span.textContent = "";
      return;
    }
    if (!span) {
      span = el("span", undefined, "git");
      button.appendChild(span);
    }
    span.textContent = text;
    span.title = gitTitle(row);
    span.hidden = false;
  });
  const active = store.project ? gitRows.get(store.project) : null;
  const head = formatGit(active);
  projectsGit.textContent = head;
  projectsGit.hidden = !head;
  syncHeadSeparator();
}

/// The separator belongs to both header lines: one alone reads better without
/// it, so it only shows while git and GitHub both have something to say.
function syncHeadSeparator() {
  projectsGitSep.hidden = projectsGit.hidden || projectsGithub.hidden;
}

/// GitHub: one line for the active project, a quiet note for the rest.
let githubRows = [];
let githubGated = false;

function githubTarget() {
  const active = projects.find((project) => project.id === store.project);
  if (active) return active;
  if (projects.length === 1) return projects[0];
  // No explicit selection: the only project that has a line to show.
  const shown = projects.filter((project) =>
    formatGithub(githubRows.find((row) => row.id === project.id)),
  );
  return shown.length === 1 ? shown[0] : null;
}

function formatGithub(row) {
  if (!row) return "";
  if (row.state === "sin repo" || row.state === "sin remoto") return "";
  if (row.state === "deadline" || row.state === "error") return "sin dato";
  if (row.state !== "ok") return row.state;
  const pull = row.pull;
  if (!pull) return "sin PR";
  const checks = pull.checks || { state: "none" };
  const states = {
    ok: "ok",
    fail: "fallan",
    pending: "pendientes",
    skip: "salteados",
  };
  const draft = pull.draft ? " (borrador)" : "";
  const checkText =
    checks.state === "none"
      ? "sin checks"
      : `checks ${states[checks.state] || checks.state}`;
  return `PR #${pull.number}${draft} · ${checkText} · ${pull.review}`;
}

function githubTitle(row) {
  if (!row || !row.pull || !row.pull.title) return "";
  return `#${row.pull.number} ${row.pull.title}`;
}

function applyGithub() {
  treeEl.querySelectorAll("button[data-project]").forEach((button) => {
    const row = githubRows.find((entry) => entry.id === button.dataset.project);
    let span = button.querySelector(".github");
    const text = githubGated ? "" : formatGithub(row);
    if (!text) {
      if (span) span.textContent = "";
      return;
    }
    if (!span) {
      span = el("span", undefined, "github");
      button.appendChild(span);
    }
    span.textContent = text;
    span.title = githubTitle(row);
    span.classList.toggle("bad", Boolean(row) && (row.state === "rate" || row.state === "sin permiso"));
    span.hidden = false;
  });
  const target = githubTarget();
  const row = target ? githubRows.find((entry) => entry.id === target.id) : null;
  const text = githubGated ? "" : formatGithub(row);
  projectsGithub.textContent = text;
  projectsGithub.hidden = !text;
  projectsGithub.title = githubTitle(row);
  const bad = row && (row.state === "rate" || row.state === "sin permiso");
  projectsGithub.classList.toggle("bad", Boolean(bad));
  githubNote.hidden = !githubGated;
  githubNote.textContent = githubGated ? "github: off" : "";
  syncHeadSeparator();
}

async function loadGithub(refresh, withLists) {
  try {
    const data = await getJSON(refresh ? "/api/github?refresh=1" : "/api/github");
    // Before overwriting the rows: the answer feeds the change notices.
    prAvisos.feed(data);
    issueAvisos.feed(data);
    githubRows = data.projects || [];
    githubGated = data.gated === true;
    applyGithub();
    // On demand only: the 5 s poll never repaints the lists.
    if (withLists) paintLists();
  } catch (_) {
    // Keep the last known line: a failed poll is not "no PR".
  }
}

/// The active project, or every project when none is open.
function listsTarget() {
  const active = projects.find((project) => project.id === store.project);
  if (active) return active;
  if (projects.length === 1) return projects[0];
  return null;
}

function listRow(kind, ref, projectName, projectId) {
  const item = el("li");
  const draft = kind === "PR" && ref.draft ? " (borrador)" : "";
  const text = `${kind} #${ref.number}${draft} ${ref.title || ""}`.trim();
  const url = typeof ref.url === "string" ? ref.url : "";
  let body;
  if (url.startsWith("https://github.com/")) {
    body = el("a", text);
    body.href = url;
    body.target = "_blank";
    body.rel = "noopener noreferrer";
  } else {
    body = el("span", text);
  }
  item.appendChild(body);
  if (projectName) item.appendChild(el("span", ` · ${projectName}`, "mark"));
  // The link still opens GitHub in another tab; the button asks the server for
  // the detail, one process per click.
  if (kind === "PR" && projectId) {
    const detail = el("button", "detalle", "pull-open");
    detail.type = "button";
    detail.title = `detalle del PR #${ref.number}`;
    detail.addEventListener("click", () => openPull(projectId, ref.number));
    item.appendChild(detail);
  }
  if (kind === "issue" && projectId) {
    const detail = el("button", "detalle", "issue-open");
    detail.type = "button";
    detail.title = `detalle del issue #${ref.number}`;
    detail.addEventListener("click", () => openIssue(projectId, ref.number));
    item.appendChild(detail);
  }
  return item;
}

let listsSignature = null;

/// One block for the short lists of the project: pulls first, then issues.
/// The signature guard keeps the focus when the poll or `r` repeats the same
/// content.
function paintLists() {
  const target = listsTarget();
  const rows = target
    ? githubRows.filter((row) => row.id === target.id)
    : githubRows;
  const signature = [
    target ? target.id : "all",
    githubGated ? "off" : "on",
    rows
      .map((row) =>
        [
          row.id,
          row.state,
          row.issues_error || "",
          row.pulls_total ?? "",
          row.pulls_truncated ? 1 : 0,
          row.issues_total ?? "",
          row.issues_truncated ? 1 : 0,
          (row.pulls || [])
            .map((pull) => `${pull.number}:${pull.title}:${pull.url}:${pull.draft ? 1 : 0}`)
            .join(","),
          (row.issues || []).map((issue) => `${issue.number}:${issue.title}:${issue.url}`).join(","),
        ].join("~"),
      )
      .join("|"),
  ].join("#");
  if (signature === listsSignature) return;
  listsSignature = signature;
  githubPulls.textContent = "";
  githubIssues.textContent = "";
  githubScope.textContent = target ? target.name : "todos";
  if (githubGated) {
    githubListsEmpty.hidden = true;
    githubListsNote.hidden = false;
    githubListsNote.textContent = "github: off";
    return;
  }
  let pulls = 0;
  let issues = 0;
  const notes = [];
  rows.forEach((row) => {
    const project = projects.find((entry) => entry.id === row.id);
    const name = project ? project.name : row.id;
    const label = rows.length > 1 ? name : "";
    (row.pulls || []).forEach((ref) => {
      githubPulls.appendChild(listRow("PR", ref, label, row.id));
      pulls += 1;
    });
    (row.issues || []).forEach((ref) => {
      githubIssues.appendChild(listRow("issue", ref, label, row.id));
      issues += 1;
    });
    if (row.issues_error) {
      notes.push(`${name}: issues ${row.issues_error}`);
    } else if (row.issues_truncated) {
      notes.push(
        `${name}: issues ${(row.issues || []).length} de ${row.issues_total}`,
      );
    }
    if (row.pulls_truncated) {
      notes.push(`${name}: PRs ${(row.pulls || []).length} de ${row.pulls_total}`);
    }
  });
  githubPulls.hidden = pulls === 0;
  githubIssues.hidden = issues === 0;
  githubListsEmpty.hidden = pulls + issues > 0;
  githubListsNote.hidden = notes.length === 0;
  githubListsNote.textContent = notes.join(" · ");
}

async function loadGit() {
  try {
    const data = await getJSON("/api/git");
    gitRows = new Map((data.projects || []).map((row) => [row.id, row]));
    gitNote.hidden = !data.truncated;
    gitNote.textContent = data.truncated ? "estado git: primeros 8 proyectos" : "";
    applyGit();
  } catch (_) {
    // Keep the last known line: a failed poll is not "clean".
  }
}

/// `1..5`: pick a section like the tab button, and bring its pane into view.
/// On desktop the tabs are hidden but the column still scrolls to the section.
function focusSection(tab) {
  setTab(tab);
  const target =
    tab === "inbox"
      ? document.getElementById("inbox-block")
      : tab === "tasks"
        ? document.getElementById("tasks-block")
        : document.getElementById(tab);
  if (target) target.scrollIntoView({ block: "nearest" });
}

/// `r`: reload the read-only sections; the project tree keeps its open folders.
async function refreshAll() {
  const now = new Date();
  const stamp = [now.getHours(), now.getMinutes(), now.getSeconds()]
    .map((value) => String(value).padStart(2, "0"))
    .join(":");
  setStatus(`actualizado ${stamp}`);
  await Promise.all([
    loadState(),
    loadEvidence(),
    loadGit(),
    loadGithub(true, true),
    loadReopen(),
  ]);
}

/// The help overlay is painted from `boot.shortcuts`: what it says is what the
/// page dispatches.
function paintHelp() {
  helpKeys.textContent = "";
  shortcuts.forEach((row) => {
    helpKeys.appendChild(el("dt", row.key));
    helpKeys.appendChild(el("dd", row.label));
  });
}

let helpReturn = null;

/// The new-session menu focuses its first button, even when `loadState` has not
/// filled `#new-shells` yet. The retry is bounded: no endless timer.
let menuReturn = null;
let menuFrames = 0;

function focusMenu() {
  if (newMenu.hidden) return;
  const first = newMenu.querySelector("button");
  if (first) {
    if (document.activeElement !== first) first.focus();
    return;
  }
  if (menuFrames >= 40) return;
  menuFrames += 1;
  requestAnimationFrame(focusMenu);
}

function openMenu() {
  if (!caps.start) return;
  if (newMenu.hidden) {
    menuReturn = document.activeElement;
    menuFrames = 0;
    newMenu.hidden = false;
  }
  focusMenu();
  // xterm can focus itself a moment later when it attaches; keep the menu for
  // a bounded window (2 s), then stop. Timers, not frames: a headless page
  // throttles `requestAnimationFrame` and the guard would never run.
  guardMenuFocus(performance.now() + 2000);
}

function guardMenuFocus(until) {
  if (newMenu.hidden || performance.now() > until) return;
  const first = newMenu.querySelector("button");
  if (first && !newMenu.contains(document.activeElement)) first.focus();
  window.setTimeout(() => guardMenuFocus(until), 50);
}

function closeMenu() {
  if (newMenu.hidden) return;
  newMenu.hidden = true;
  menuFrames = 40;
  if (menuReturn && menuReturn.isConnected) menuReturn.focus();
  menuReturn = null;
}

function toggleHelp(open) {
  const show = open ?? helpView.hidden;
  if (show) {
    helpReturn = document.activeElement;
    paintHelp();
    helpView.hidden = false;
    helpClose.focus();
  } else {
    helpView.hidden = true;
    if (helpReturn && helpReturn.isConnected) helpReturn.focus();
    helpReturn = null;
  }
}

function runShortcut(action) {
  if (action.startsWith("section:")) {
    focusSection(action.slice("section:".length));
    return;
  }
  switch (action) {
    case "new":
      if (newButton.disabled) {
        setStatus("crear requiere --allow-start");
        return;
      }
      openMenu();
      break;
    case "search":
      searchInput.focus();
      searchInput.select();
      break;
    case "close":
      closeButton.click();
      break;
    case "right":
      toggleRight.click();
      break;
    case "refresh":
      refreshAll();
      break;
    case "help":
      toggleHelp();
      break;
    default:
      break;
  }
}

/// One keydown for the whole page. It steps aside for the terminal, fields,
/// modifiers, IME and repeats, so the PTY keeps every key it needs.
function onKeydown(event) {
  if (event.defaultPrevented || event.isComposing || event.repeat) return;
  if (event.ctrlKey || event.metaKey || event.altKey) return;
  const field = (node) =>
    Boolean(
      node &&
        node.closest &&
        node.closest(
          "#term, .xterm, textarea, input, select, [contenteditable='true']",
        ),
    );
  // With the focus in the terminal no shortcut fires: its keys are the PTY's.
  if (field(event.target) || field(document.activeElement)) return;

  const helpOpen = !helpView.hidden;
  const receiptOpen = !receiptView.hidden;
  const pullOpen = !pullView.hidden;
  const issueOpen = !issueView.hidden;
  if (
    helpOpen ||
    receiptOpen ||
    pullOpen ||
    issueOpen ||
    !fileView.hidden ||
    !newMenu.hidden
  ) {
    if (event.key === "Escape") {
      if (helpOpen) toggleHelp(false);
      else if (receiptOpen) closeReceipt();
      else if (pullOpen) closePull();
      else if (issueOpen) closeIssue();
      else if (!fileView.hidden) fileView.hidden = true;
      else closeMenu();
      event.preventDefault();
      return;
    }
    if (helpOpen && event.key === "?") {
      toggleHelp(false);
      event.preventDefault();
    }
    return;
  }

  const action = shortcutActions.get(event.key);
  if (!action) return;
  event.preventDefault();
  runShortcut(action);
}

function childList(item) {
  let list = item.querySelector("ul");
  if (!list) {
    list = el("ul");
    item.appendChild(list);
  }
  return list;
}

/// Projects a shell may be opened in: declared with `--project` or the root of
/// `--dir`. A project that only a delegated session knows is not a target.
function creableProjects() {
  return projects.filter((project) =>
    (project.sources || []).some(
      (source) => source === "project" || source === "dir",
    ),
  );
}

function projectName(id) {
  const project = projects.find((entry) => entry.id === id);
  return project ? project.name : id;
}

function projectLabel(session) {
  return session.project
    ? `proyecto: ${projectName(session.project)}`
    : "sin proyecto";
}

/// Name shown to a person: the daemon's title when present, else the label the
/// page already derived from the command. Never `null` on screen.
function sessionName(info) {
  if (!info) return "?";
  return info.title || info.label || info.id8 || info.id;
}

/// One `shell en <project>` per creable project, the active one first. With no
/// projects the plain `shell` keeps the server root.
function renderNewShells() {
  newShells.textContent = "";
  const creable = creableProjects();
  if (!creable.length) {
    const button = el("button", "shell");
    button.type = "button";
    button.setAttribute("aria-label", "shell en el root del servidor");
    button.disabled = !caps.start;
    button.addEventListener("click", () => createSession("shell", null, null));
    newShells.appendChild(button);
    // The list can arrive after `c`: an open menu takes the first button.
    if (!newMenu.hidden) focusMenu();
    return;
  }
  const active = creable.find((project) => project.id === store.project);
  const ordered = active
    ? [active].concat(creable.filter((project) => project.id !== active.id))
    : creable;
  ordered.forEach((project) => {
    const button = el("button", `shell en ${project.name}`);
    button.type = "button";
    button.setAttribute("aria-label", `shell en ${project.name}`);
    button.title = project.root;
    button.disabled = !caps.start;
    button.addEventListener("click", () =>
      createSession("shell", null, project.id),
    );
    newShells.appendChild(button);
  });
  // The list can arrive after `c`: an open menu takes the first button.
  if (!newMenu.hidden) focusMenu();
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
      button.dataset.project = project.id;
      button.addEventListener("click", async () => {
        const open = button.classList.toggle("open");
        const sub = childList(item);
        sub.hidden = !open;
        const previous = store.project;
        store.project = open ? project.id : null;
        // Results (and the box) are of one project: another one would lie.
        if (store.project !== previous) {
          clearSearch();
          paintSearchPlaceholder();
        }
        saveStore();
        renderNewShells();
        applyGit();
        applyGithub();
        paintLists();
        if (open && !sub.childElementCount) await loadDir(project, "", sub);
      });
      item.appendChild(button);
      list.appendChild(item);
    });
    if (!projects.length) list.appendChild(el("li", "sin proyectos", "empty"));
    treeEl.appendChild(list);
    renderNewShells();
    if (!newMenu.hidden) focusMenu();
    paintSearchPlaceholder();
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

async function openFile(project, path, line) {
  fileContext = { root: project.root, path };
  fileTitle.textContent = path;
  fileLines.textContent = "";
  fileView.hidden = false;
  fileCopy.textContent = "copiar ruta";
  try {
    const query = `project=${encodeURIComponent(project.id)}&path=${encodeURIComponent(path)}`;
    const data = await getJSON(`/api/file?${query}`);
    if (data.binary) {
      fileLines.appendChild(el("div", `binario · ${data.size} bytes`, "empty"));
      return;
    }
    const lines = (data.content || "").split("\n");
    if (lines.length && lines[lines.length - 1] === "") lines.pop();
    lines.forEach((text, index) => {
      const row = el("div", undefined, "line");
      row.dataset.line = String(index + 1);
      row.appendChild(el("span", String(index + 1), "num"));
      row.appendChild(el("span", text, "text"));
      fileLines.appendChild(row);
    });
    if (!lines.length) fileLines.appendChild(el("div", "(vacío)", "empty"));
    // A search result opens the file at its line: the file may have changed
    // since the search, so it centers on whatever line that number is now.
    if (line) {
      const target = fileLines.querySelector(`[data-line="${line}"]`);
      if (target) {
        target.classList.add("hit");
        target.scrollIntoView({ block: "center" });
      }
    }
  } catch (error) {
    fileLines.appendChild(el("div", error.message, "empty"));
  }
}

async function copyPath() {
  if (!fileContext) return;
  const full = `${fileContext.root.replace(/[\\/]+$/, "")}/${fileContext.path}`;
  try {
    await navigator.clipboard.writeText(full);
    fileCopy.textContent = "copiada";
  } catch (_) {
    fileCopy.textContent = "no se pudo copiar";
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

/// The open diff viewer: the poll repaints only the summary, so an open file
/// survives it. `session` is the one it was read for.
let diffOpen = null;

function closeDiff() {
  diffOpen = null;
  diffView.hidden = true;
  diffView.textContent = "";
  diffSummary.hidden = false;
}

function renderDiff() {
  const info = sessions.find((session) => session.id === current);
  const diff = info && info.diff;
  if (diffOpen && diffOpen.session !== current) closeDiff();
  paintReceipts();
  diffSummary.textContent = "";
  if (!current) {
    diffSummary.className = "empty";
    diffSummary.textContent = "abrí una sesión";
    return;
  }
  if (!diff) {
    diffSummary.className = "empty";
    diffSummary.textContent = "sin diff";
    return;
  }
  if (!diff.available) {
    diffSummary.className = "";
    diffSummary.textContent = diff.error || "no disponible";
    // The reason can be retried (and left) from the viewer.
    const open = el("button", "ver diff");
    open.type = "button";
    open.addEventListener("click", () => openDiff());
    diffSummary.appendChild(open);
    return;
  }
  const changed = diff.files > 0 || diff.added > 0 || diff.removed > 0;
  if (!changed) {
    diffSummary.className = "empty";
    diffSummary.textContent = "sin cambios";
    return;
  }
  diffSummary.className = "";
  const parts = [`${diff.files} archivos`, `+${diff.added}`, `−${diff.removed}`];
  if (diff.untracked) parts.push(`${diff.untracked} sin trackear`);
  diffSummary.appendChild(el("span", parts.join(" · ")));
  const open = el("button", "ver diff");
  open.type = "button";
  open.addEventListener("click", () => openDiff());
  diffSummary.appendChild(open);
}

/// One request on demand: the patch never enters the 5 s poll.
async function openDiff() {
  if (!current) return;
  const session = current;
  diffSummary.hidden = true;
  diffView.hidden = false;
  diffView.textContent = "cargando…";
  try {
    const data = await getJSON(`/api/diff?session=${encodeURIComponent(session)}`);
    if (current !== session) return;
    const selected = diffOpen && diffOpen.session === session ? diffOpen.selected : 0;
    diffOpen = { session, selected };
    paintDiff(data);
  } catch (error) {
    diffView.textContent = `no se pudo leer: ${error.message}`;
  }
}

function paintDiff(data) {
  diffView.textContent = "";
  // The bar comes first: a failed read must still be refreshable and closable.
  const bar = el("div", null, "diff-bar");
  const refresh = el("button", "refrescar");
  refresh.type = "button";
  refresh.addEventListener("click", () => openDiff());
  const close = el("button", "cerrar");
  close.type = "button";
  close.addEventListener("click", () => closeDiff());
  bar.appendChild(refresh);
  bar.appendChild(close);
  diffView.appendChild(bar);
  if (!data.available) {
    diffView.appendChild(el("p", data.reason || "no disponible", "empty"));
    return;
  }

  const files = data.files || [];
  if (!files.length) diffView.appendChild(el("p", "sin cambios", "empty"));
  const list = el("ul", null, "diff-files");
  files.forEach((file, index) => {
    const item = el("li");
    const button = el("button", null, "diff-file");
    button.type = "button";
    if (diffOpen && diffOpen.selected === index) button.classList.add("active");
    button.appendChild(el("span", file.path, "path"));
    button.appendChild(
      el("span", `${file.status} · +${file.added} −${file.removed}`, "counts"),
    );
    button.addEventListener("click", () => {
      if (!diffOpen) return;
      diffOpen.selected = index;
      paintDiff(data);
    });
    item.appendChild(button);
    list.appendChild(item);
  });
  diffView.appendChild(list);

  const selected = files[diffOpen ? diffOpen.selected : 0];
  if (selected) {
    const rows = el("div", null, "diff-rows");
    selected.lines.forEach((row) => {
      const line = el("div", null, `diff-row ${row.kind}`);
      line.appendChild(el("span", row.line === null || row.line === undefined ? "" : String(row.line), "num"));
      line.appendChild(el("span", row.text, "text"));
      rows.appendChild(line);
    });
    diffView.appendChild(rows);
  }
  const notes = data.notes || [];
  notes.forEach((note) => diffView.appendChild(el("p", note, "diff-note")));
  // The API note already says where the rest is; do not say it twice.
  const said = notes.some((note) => note.includes("el resto"));
  if (data.truncated && !said) {
    diffView.appendChild(
      el("p", "el resto se ve en el panel (Prefijo+G) o en la terminal", "diff-note"),
    );
  }
}

/// The receipts of the project: read on demand, never in the poll.
let receiptRows = [];

function receiptCandidate() {
  const info = sessions.find((session) => session.id === current);
  const flow = info && info.flow;
  return (flow && flow.candidate) || null;
}

async function loadReceipts() {
  try {
    const data = await getJSON("/api/receipts");
    receiptRows = data.receipts || [];
  } catch (_) {
    receiptRows = [];
  }
  paintReceipts();
}

let receiptSignature = null;

function paintReceipts() {
  const candidate = receiptCandidate();
  // The poll repaints the page every 5 s: an unchanged list must not lose the
  // focus of the row someone is on.
  const signature = `${candidate}|${receiptRows.map((row) => row.id).join(",")}`;
  if (signature === receiptSignature && receiptRows.length > 0) return;
  receiptSignature = signature;
  receiptsEl.textContent = "";
  receiptsEmpty.hidden = receiptRows.length > 0;
  receiptsReload.hidden = receiptRows.length === 0;
  receiptRows.forEach((row) => {
    const item = el("li");
    const button = el("button", null, "receipt");
    button.type = "button";
    const age =
      row.age_ms === null || row.age_ms === undefined
        ? "sin edad"
        : formatAge(row.age_ms);
    button.appendChild(
      el("span", `${row.verdict} · ${row.passed}/${row.checks} · ${age}`, "line"),
    );
    let mark = "sin candidato";
    if (candidate) {
      mark = row.candidate === candidate ? "vigente" : "de otro candidato";
      if (row.candidate === candidate) button.classList.add("vigente");
    }
    button.appendChild(
      el("span", `${String(row.candidate).slice(0, 8)} · ${mark}`, "mark"),
    );
    button.addEventListener("click", () => openReceipt(row.id));
    item.appendChild(button);
    receiptsEl.appendChild(item);
  });
}

async function openReceipt(id) {
  receiptTitle.textContent = `recibo ${id.slice(0, 24)}`;
  receiptBody.textContent = "cargando…";
  receiptView.hidden = false;
  try {
    const data = await getJSON(`/api/receipts/${encodeURIComponent(id)}`);
    paintReceipt(data);
  } catch (error) {
    receiptBody.textContent = `no se pudo leer: ${error.message}`;
  }
}

function paintReceipt(data) {
  receiptBody.textContent = "";
  const receipt = data.receipt || {};
  const checks = receipt.checks || [];
  receiptTitle.textContent = `${receipt.verdict || "recibo"} · ${receipt.passed || 0}/${checks.length}`;
  checks.forEach((check) => {
    const block = el("div", null, `receipt-check ${check.ok ? "ok" : "fallo"}`);
    block.appendChild(
      el(
        "p",
        `${check.ok ? "ok" : "fallo"} · ${check.name} · exit ${check.exit_code === null || check.exit_code === undefined ? "?" : check.exit_code} · ${check.duration_ms} ms`,
        "receipt-head",
      ),
    );
    if (check.command && check.command.length) {
      block.appendChild(el("code", check.command.join(" "), "receipt-command"));
    }
    if (check.findings && check.findings.length) {
      const list = el("ul", null, "receipt-findings");
      check.findings.forEach((finding) => list.appendChild(el("li", finding)));
      block.appendChild(list);
    }
    if (check.output) block.appendChild(el("pre", check.output, "receipt-output"));
    receiptBody.appendChild(block);
  });
  if (!checks.length) receiptBody.appendChild(el("p", "sin checks", "empty"));
  if (data.truncated) {
    receiptBody.appendChild(
      el("p", "salida recortada; el archivo del recibo tiene todo", "empty"),
    );
  }
}

function closeReceipt() {
  receiptView.hidden = true;
  receiptBody.textContent = "";
}

/// The PR detail is on demand: one request per click, cached 30 s on the
/// server. The poll never touches this modal. A sequence makes the last click
/// win over an earlier answer still in flight, like the issue detail.
let pullSeq = 0;

async function openPull(projectId, number) {
  const seq = ++pullSeq;
  pullTitle.textContent = `PR #${number}`;
  pullBody.textContent = "cargando…";
  pullView.hidden = false;
  try {
    const data = await getJSON(
      `/api/github/pull?project=${encodeURIComponent(projectId)}&number=${encodeURIComponent(number)}`,
    );
    if (seq !== pullSeq) return;
    paintPull(data);
  } catch (error) {
    if (seq !== pullSeq) return;
    pullBody.textContent = `no se pudo leer: ${error.message}`;
  }
}

function paintPull(data) {
  pullBody.textContent = "";
  const pull = data.pull;
  if (!pull) {
    pullBody.appendChild(el("p", data.state || "sin dato", "empty"));
    return;
  }
  const meta = [pull.state, pull.review];
  if (pull.isDraft) meta.push("borrador");
  if (pull.mergeable && pull.mergeable !== "UNKNOWN") {
    meta.push(String(pull.mergeable).toLowerCase());
  }
  pullTitle.textContent = `PR #${pull.number}`;
  pullBody.appendChild(el("p", meta.join(" · "), "receipt-head"));
  if (pull.title) pullBody.appendChild(el("p", pull.title, "line"));
  if (pull.head) pullBody.appendChild(el("p", `rama: ${pull.head}`, "empty"));
  if (pull.url && String(pull.url).startsWith("https://github.com/")) {
    const link = el("a", "abrir en GitHub");
    link.href = pull.url;
    link.target = "_blank";
    link.rel = "noopener noreferrer";
    pullBody.appendChild(link);
  }
  const checks = data.checks || { items: [] };
  const items = checks.items || [];
  if (!items.length) pullBody.appendChild(el("p", "sin checks", "empty"));
  items.forEach((check) => {
    const tone = check.state === "ok" ? "ok" : check.state === "fail" ? "fallo" : "";
    const block = el("div", null, `receipt-check ${tone}`.trim());
    const head = el("p", null, "receipt-head");
    head.appendChild(document.createTextNode(`${check.state} · `));
    if (check.url && String(check.url).startsWith("https://github.com/")) {
      const link = el("a", check.name);
      link.href = check.url;
      link.target = "_blank";
      link.rel = "noopener noreferrer";
      head.appendChild(link);
    } else {
      head.appendChild(document.createTextNode(check.name));
    }
    block.appendChild(head);
    pullBody.appendChild(block);
  });
  if (checks.truncated) {
    pullBody.appendChild(el("p", "checks recortados; el PR tiene más", "empty"));
  }
  paintComments(pullBody, data.comments, "PR");
}

function closePull() {
  pullSeq += 1;
  pullView.hidden = true;
  pullBody.textContent = "";
}

/// The issue detail is on demand, its own modal: one request per click,
/// cached 30 s on the server, and the poll never touches it. A sequence makes
/// the last click win over an earlier answer still in flight.
let issueSeq = 0;

async function openIssue(projectId, number) {
  const seq = ++issueSeq;
  issueTitle.textContent = `issue #${number}`;
  issueBody.textContent = "cargando…";
  issueView.hidden = false;
  try {
    const data = await getJSON(
      `/api/github/issue?project=${encodeURIComponent(projectId)}&number=${encodeURIComponent(number)}`,
    );
    if (seq !== issueSeq) return;
    paintIssue(data);
  } catch (error) {
    if (seq !== issueSeq) return;
    issueBody.textContent = `no se pudo leer: ${error.message}`;
  }
}

/// Built with textContent/el() only: a body with HTML or Markdown is shown as
/// literal text, never parsed.
function paintIssue(data) {
  issueBody.textContent = "";
  const issue = data.issue;
  if (!issue) {
    issueBody.appendChild(el("p", data.state || "sin dato", "empty"));
    return;
  }
  issueTitle.textContent = `issue #${issue.number}`;
  const meta = [issue.state];
  if (issue.stateReason) meta.push(issue.stateReason);
  if (issue.author) meta.push(`por ${issue.author}`);
  issueBody.appendChild(el("p", meta.join(" · "), "receipt-head"));
  if (issue.title) issueBody.appendChild(el("p", issue.title, "line"));
  if (issue.labels && issue.labels.length) {
    issueBody.appendChild(el("p", `etiquetas: ${issue.labels.join(", ")}`, "empty"));
  }
  if (issue.url && String(issue.url).startsWith("https://github.com/")) {
    const link = el("a", "abrir en GitHub");
    link.href = issue.url;
    link.target = "_blank";
    link.rel = "noopener noreferrer";
    issueBody.appendChild(link);
  }
  if (issue.body) {
    issueBody.appendChild(el("p", issue.body, "issue-body"));
  } else {
    issueBody.appendChild(el("p", "sin cuerpo", "empty"));
  }
  if (issue.bodyTruncated) {
    issueBody.appendChild(
      el("p", "cuerpo recortado; abrir en GitHub para verlo completo", "empty"),
    );
  }
  if (issue.labelsTruncated) {
    issueBody.appendChild(
      el("p", "etiquetas recortadas; el issue tiene más", "empty"),
    );
  }
  paintComments(issueBody, data.comments, "issue");
}

/// The comment block of an issue or PR modal, built as text only: HTML in a
/// body is shown literally, and a link only for a github.com URL.
function paintComments(container, comments, kind) {
  if (!comments) return;
  if (comments.state !== "ok") {
    container.appendChild(el("p", `comentarios: ${comments.state}`, "empty"));
    return;
  }
  const items = comments.items || [];
  if (!items.length) {
    container.appendChild(
      el(
        "p",
        kind === "PR" ? "sin comentarios de conversación" : "sin comentarios",
        "empty",
      ),
    );
  } else {
    container.appendChild(
      el("p", `comentarios (${items.length} de ${comments.total})`, "receipt-head"),
    );
    items.forEach((comment) => {
      const block = el("div", null, "receipt-check comment");
      const head = el("p", null, "receipt-head");
      const author = comment.author || "ghost";
      if (
        comment.url &&
        String(comment.url).startsWith("https://github.com/")
      ) {
        const link = el("a", author);
        link.href = comment.url;
        link.target = "_blank";
        link.rel = "noopener noreferrer";
        head.appendChild(link);
      } else {
        head.appendChild(document.createTextNode(author));
      }
      if (comment.minimized) head.appendChild(document.createTextNode(" · minimizado"));
      if (comment.bodyTruncated) head.appendChild(document.createTextNode(" · recortado"));
      block.appendChild(head);
      if (comment.body) {
        block.appendChild(el("p", comment.body, "issue-body"));
      } else {
        block.appendChild(el("p", "sin texto", "empty"));
      }
      container.appendChild(block);
    });
  }
  if (comments.truncated) {
    container.appendChild(
      el("p", "comentarios recortados; abrir en GitHub para ver más", "empty"),
    );
  }
}

function closeIssue() {
  issueSeq += 1;
  issueView.hidden = true;
  issueBody.textContent = "";
}

/// Search is of one project: the active one, or the only one there is.
function searchProject() {
  const active = projects.find((project) => project.id === store.project);
  if (active) return active;
  return projects.length === 1 ? projects[0] : null;
}

let searchSeq = 0;

/// Whether an answer may paint: it belongs to the current request, the project
/// it was asked for is still the active one, and the box still holds the same
/// text (Enter with "a" and typing "b" before the answer must not paint "a"
/// under "b"). A newer search, `Esc` or a project change bumps the sequence.
function shouldPaintSearch(
  seq,
  current,
  projectId,
  activeProjectId,
  asked,
  currentQuery,
) {
  return (
    seq === current &&
    projectId === activeProjectId &&
    asked === currentQuery
  );
}

function clearSearch() {
  searchSeq += 1;
  searchInput.value = "";
  searchResults.hidden = true;
  searchResults.textContent = "";
}

function paintSearchPlaceholder() {
  const project = searchProject();
  const scope = project ? `buscar en ${project.name}` : "elegí un proyecto en el árbol";
  searchInput.placeholder = scope;
  // Also as text: the placeholder alone is invisible once something is typed.
  searchScope.textContent = scope;
  searchScope.title = project ? project.root : "";
}

async function runSearch() {
  const q = searchInput.value.trim();
  const project = searchProject();
  // A newer search (or a clear) invalidates this answer before it returns.
  const seq = ++searchSeq;
  if (!project) {
    searchResults.hidden = false;
    searchResults.textContent = "";
    searchResults.appendChild(el("li", "elegí un proyecto en el árbol", "empty"));
    return;
  }
  if (q.length < 2) return;
  searchResults.hidden = false;
  searchResults.textContent = "";
  searchResults.appendChild(el("li", "buscando…", "empty"));
  try {
    const query = `project=${encodeURIComponent(project.id)}&q=${encodeURIComponent(q)}`;
    const data = await getJSON(`/api/search?${query}`);
    const active = searchProject();
    if (
      !shouldPaintSearch(
        seq,
        searchSeq,
        project.id,
        active ? active.id : null,
        q,
        searchInput.value.trim(),
      )
    ) {
      return;
    }
    paintSearch(data, project);
  } catch (error) {
    const active = searchProject();
    if (
      !shouldPaintSearch(
        seq,
        searchSeq,
        project.id,
        active ? active.id : null,
        q,
        searchInput.value.trim(),
      )
    ) {
      return;
    }
    searchResults.textContent = "";
    searchResults.appendChild(el("li", `no se pudo buscar: ${error.message}`, "empty"));
  }
}

function paintSearch(data, project) {
  searchResults.textContent = "";
  const files = data.files || [];
  const scanned = data.scanned || { files: 0, bytes: 0 };
  if (!files.length) {
    const what = `${scanned.files} archivos · ${Math.round(scanned.bytes / 1024)} KB recorridos`;
    searchResults.appendChild(el("li", `sin resultados · ${what}`, "empty"));
    // An empty answer can still be a cut one: say so, like the non-empty case.
    if (data.truncated || data.deadline) {
      searchResults.appendChild(
        el("li", data.deadline ? "se acabó el tiempo" : "resultado recortado", "empty"),
      );
    }
    return;
  }
  files.forEach((file) => {
    const item = el("li", null, "search-file");
    const path = el("button", file.path, "search-path");
    path.type = "button";
    path.addEventListener("click", () => openFile(project, file.path));
    item.appendChild(path);
    (file.lines || []).forEach((row) => {
      const line = el(
        "button",
        `${row.line}: ${row.text}`,
        "search-line",
      );
      line.type = "button";
      line.title = `abrir ${file.path} en la línea ${row.line}`;
      line.addEventListener("click", () => openFile(project, file.path, row.line));
      item.appendChild(line);
    });
    searchResults.appendChild(item);
  });
  if (data.truncated) {
    const why = data.deadline ? "se acabó el tiempo" : "resultado recortado";
    searchResults.appendChild(el("li", why, "empty"));
  }
}

function formatAge(ms) {
  if (ms === null || ms === undefined) return "sin edad";
  const seconds = Math.max(0, Math.floor(ms / 1000));
  if (seconds < 60) return `hace ${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `hace ${minutes}m`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `hace ${hours}h`;
  return `hace ${Math.floor(hours / 24)}d`;
}

function goToSession(id) {
  const info = sessions.find((session) => session.id === id);
  if (!info || !info.alive) {
    setBanner("sesión cerrada", true);
    return;
  }
  addTab(id);
}

async function copyAck(id) {
  const info = sessions.find((session) => session.id === id);
  const candidate = info && info.flow && info.flow.candidate;
  if (!candidate) {
    setBanner("sin candidato para acusar", true);
    return;
  }
  try {
    await navigator.clipboard.writeText(
      `harpe review ack --candidate ${candidate} --approve`,
    );
    setBanner("copiado", false);
  } catch (_) {
    setBanner("no se pudo copiar", true);
  }
}

/// Acknowledges the current candidate of a row through the server. The click is
/// the explicit approval, so the dialog names the hash and the zero counts the
/// artifact will carry, exactly like `ack` without `--findings`.
async function ackSession(id) {
  if (!caps.write) {
    setBanner("requiere --allow-write", true);
    return;
  }
  const info = sessions.find((session) => session.id === id);
  const candidate = info && info.flow && info.flow.candidate;
  if (!candidate) {
    setBanner("sin candidato", true);
    return;
  }
  const short = candidate.slice(0, 8);
  const ok = window.confirm(
    `¿acusar el candidato ${short}?\n\nacuse sin conteo de hallazgos (como ack sin --findings)`,
  );
  if (!ok) return;
  try {
    const data = await getJSON("/api/review/ack", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ session: id, candidate }),
    });
    setBanner(data.already ? "acuse registrado · ya estaba" : "acuse registrado", false);
    await loadState();
  } catch (error) {
    if (error.status === 403) setBanner("requiere --allow-write", true);
    else if (error.status === 404) setBanner("sin candidato", true);
    else setBanner(error.message, true);
  }
}

/// Freezes the current candidate of a row. The click is the approval; the
/// dialog names the hash and, when the routing table already knows it, the
/// level that will be frozen.
async function freezeSession(id) {
  if (!caps.write) {
    setBanner("requiere --allow-write", true);
    return;
  }
  const info = sessions.find((session) => session.id === id);
  const candidate = info && info.flow && info.flow.candidate;
  if (!candidate) {
    setBanner("sin candidato", true);
    return;
  }
  const short = candidate.slice(0, 8);
  const level = info.routing && info.routing.level;
  const message = level
    ? `¿congelar el candidato ${short}?\n\nnivel: ${level}`
    : `¿congelar el candidato ${short}?`;
  if (!window.confirm(message)) return;
  try {
    const data = await getJSON("/api/review/freeze", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ session: id, candidate }),
    });
    setBanner(data.already ? "congelado · ya estaba" : "congelado", false);
    await loadState();
  } catch (error) {
    if (error.status === 403) setBanner("requiere --allow-write", true);
    else if (error.status === 404) setBanner("sin candidato", true);
    else setBanner(error.message, true);
  }
}

/// The title carries the pending count; only a successful poll moves it, so a
/// daemon that stops answering leaves the last number alone.
function setTitle(pending) {
  document.title = pending > 0 ? `(${pending}) harpe · home` : "harpe · home";
}

/// Whether a notice may be shown right now: the switch, the API and the
/// permission. The queue lives in `/avisos.js` so Node can test it.
function canNotify() {
  return (
    store.notify &&
    typeof Notification === "function" &&
    Notification.permission === "granted"
  );
}

function showNotice(text) {
  try {
    new Notification(text);
    return true;
  } catch (_) {
    // Some engines refuse notifications without a service worker.
    return false;
  }
}

/// One cooldown for every notice: the inbox and the PR share the same 10 s, so
/// a burst never sounds twice.
const noticeCooldown = { at: Number.NEGATIVE_INFINITY };

/// The inbox queue: rows keyed by id and reasons, the pending count as title.
/// The notice combines the reasons of the whole flush, as in 0.29.
const avisos = window.HarpeAvisos.createAvisos({
  now: () => Date.now(),
  notify: showNotice,
  setTitle,
  getEnabled: canNotify,
  keyOf: window.HarpeAvisos.rowKey,
  textOf: (_row, rows) => {
    const reasons = [...new Set(rows.flatMap((item) => item.reasons || []))];
    return `bandeja · ${reasons.join(", ") || "pendiente"}`;
  },
  cooldown: noticeCooldown,
});

/// The PR queue: one signature per project, fed with each `/api/github`
/// answer; the counts and the PR number are part of it.
const prAvisos = window.HarpeAvisos.createPrAvisos({
  now: () => Date.now(),
  notify: showNotice,
  getEnabled: canNotify,
  projectName,
  cooldown: noticeCooldown,
});

/// The issue queue: recent issue changes (new, closed, reopened) of each
/// project, fed with the same `/api/github` answer and shared cooldown.
const issueAvisos = window.HarpeAvisos.createIssueAvisos({
  now: () => Date.now(),
  notify: showNotice,
  getEnabled: canNotify,
  projectName,
  cooldown: noticeCooldown,
});
/// The permission can be revoked after the switch was turned on, and a prompt
/// can be dismissed: the label follows what the browser actually allows.
let notifyBlocked = false;

function paintNotify() {
  const granted =
    typeof Notification === "function" && Notification.permission === "granted";
  const blocked =
    !granted &&
    (notifyBlocked ||
      (typeof Notification === "function" &&
        Notification.permission === "denied"));
  const text =
    store.notify && granted
      ? "avisos: on"
      : blocked
        ? "avisos: sin permiso"
        : "avisos: off";
  notifyButton.textContent = text;
  notifyButton.setAttribute("aria-pressed", String(store.notify && granted));
}

async function toggleNotify() {
  if (store.notify) {
    store.notify = false;
    // Whatever was queued is dropped with the switch: it must not sound later.
    avisos.clearPending();
    prAvisos.clearPending();
    issueAvisos.clearPending();
    saveStore();
    paintNotify();
    return;
  }
  if (typeof Notification !== "function") {
    paintNotify();
    return;
  }
  if (Notification.permission === "default") {
    try {
      await Notification.requestPermission();
    } catch (_) {
      // The control shows the outcome below either way.
    }
  }
  store.notify = Notification.permission === "granted";
  notifyBlocked = !store.notify;
  saveStore();
  paintNotify();
}

function renderInbox(state) {
  const daemonDown = Boolean(state.daemon && state.daemon.ok === false);
  const rows = daemonDown ? [] : state.inbox || [];
  inboxTitle.textContent = `bandeja (${rows.length})`;
  if (!daemonDown) {
    // The module paints the title and announces the edges it may show.
    avisos.update(state.inbox || []);
    // The permission can be revoked with the page open: the label follows.
    paintNotify();
  }
  inboxEl.textContent = "";
  if (daemonDown) {
    inboxEmpty.hidden = false;
    inboxEmpty.textContent = "daemon no responde";
    return;
  }
  inboxEmpty.textContent = "sin pendientes";
  inboxEmpty.hidden = rows.length > 0;
  rows.slice(0, 8).forEach((row) => {
    const item = el("li");
    const reason = (row.reasons || []).join(", ");
    const go = el(
      "button",
      `${row.label || row.id8 || "?"} · ${reason} · ${formatAge(row.age_ms)}`,
      "inbox-go",
    );
    go.type = "button";
    go.setAttribute("aria-label", `ir a ${row.label || row.id8 || row.id}`);
    go.addEventListener("click", () => goToSession(row.id));
    item.appendChild(go);
    if ((row.reasons || []).includes("acuse")) {
      const copy = el("button", "copiar acuse", "inbox-copy");
      copy.type = "button";
      copy.addEventListener("click", () => copyAck(row.id));
      item.appendChild(copy);
      // Two decisions, two buttons: freeze decides what is reviewed, ack
      // accepts it. The workflow stays in `ack-required` until the ack.
      const info = sessions.find((session) => session.id === row.id);
      const frozen = Boolean(info && info.flow && info.flow.frozen);
      const action = frozen
        ? el("button", "acusar", "inbox-ack")
        : el("button", "congelar", "inbox-freeze");
      action.type = "button";
      action.disabled = !caps.write;
      if (!caps.write) action.title = "requiere --allow-write";
      action.setAttribute(
        "aria-label",
        `${frozen ? "acusar" : "congelar"} el candidato de ${row.label || row.id8 || row.id}`,
      );
      action.addEventListener("click", () =>
        frozen ? ackSession(row.id) : freezeSession(row.id),
      );
      item.appendChild(action);
    }
    inboxEl.appendChild(item);
  });
  if (rows.length > 8) {
    inboxEl.appendChild(el("li", `+${rows.length - 8}`, "inbox-more"));
  }
}

function taskCount(count, one, many) {
  return count === 1 ? `1 ${one}` : `${count} ${many}`;
}

function paintTasks() {
  const open = taskRows.filter((row) => row.open).length;
  const closed = taskRows.length - open;
  tasksCount.textContent = `${taskCount(open, "abierta", "abiertas")} · ${taskCount(
    closed,
    "cerrada",
    "cerradas",
  )}`;
  tasksFilter.querySelectorAll("button").forEach((button) => {
    button.classList.toggle("active", button.dataset.filter === store.tasks);
  });
  const visible = taskRows.filter((row) => {
    if (store.tasks === "todas") return true;
    return store.tasks === "abiertas" ? row.open : !row.open;
  });
  tasksEl.textContent = "";
  tasksEmpty.hidden = visible.length > 0;
  tasksHint.hidden = taskRows.length > 0;
  visible.forEach((row) => {
    const item = el("li");
    const parts = [row.title || row.id, row.open ? "abierta" : "cerrada"];
    parts.push(row.age_days === null || row.age_days === undefined ? "sin fecha" : `hace ${row.age_days}d`);
    if (row.open) parts.push(row.pending === 1 ? "1 pendiente" : `${row.pending} pendientes`);
    parts.push(row.sessions && row.sessions.length ? row.sessions.join(", ") : "sin sesión");
    item.appendChild(el("span", parts.join(" · "), "task-text"));
    const ids = row.session_ids || [];
    const labels = row.sessions || [];
    ids.forEach((id, index) => {
      const button = el("button", "ir", "task-go");
      button.type = "button";
      button.setAttribute("aria-label", `ir a ${labels[index] || id}`);
      button.addEventListener("click", () => goToSession(id));
      item.appendChild(button);
    });
    tasksEl.appendChild(item);
  });
}

function renderTasks(state) {
  taskRows = Array.isArray(state.tasks) ? state.tasks : [];
  paintTasks();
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
  // The diff is per session, and changing the section leaves the viewer.
  closeDiff();
  document.querySelectorAll("#tabs button").forEach((button) => {
    button.classList.toggle("active", button.dataset.tab === tab);
  });
  if (terminal) terminal.applyFit(true);
}

async function poll() {
  await loadState();
  if (current) {
    const info = sessions.find((session) => session.id === current);
    if (!info || !info.alive) {
      if (terminal && terminal.socket) {
        terminal.detach();
        setBanner("la sesión se cerró", true);
      }
    }
  }
  tick += 1;
  if (tick % 2 === 0) await loadEvidence();
  if (tick % 3 === 0) await loadGit();
  if (tick % 3 === 0) await loadReopen();
  if (tick % 3 === 0) await loadGithub();
}

function bind() {
  document.getElementById("file-close").addEventListener("click", () => {
    fileView.hidden = true;
  });
  fileCopy.addEventListener("click", () => copyPath());
  fileView.addEventListener("click", (event) => {
    if (event.target === fileView) fileView.hidden = true;
  });
  // Bubble, so the terminal and the fields see their own keys first.
  document.addEventListener("keydown", onKeydown);
  helpClose.addEventListener("click", () => toggleHelp(false));
  notifyButton.addEventListener("click", () => toggleNotify());
  paintNotify();
  receiptClose.addEventListener("click", () => closeReceipt());
  receiptView.addEventListener("click", (event) => {
    if (event.target === receiptView) closeReceipt();
  });
  pullClose.addEventListener("click", () => closePull());
  pullView.addEventListener("click", (event) => {
    if (event.target === pullView) closePull();
  });
  issueClose.addEventListener("click", () => closeIssue());
  issueView.addEventListener("click", (event) => {
    if (event.target === issueView) closeIssue();
  });
  receiptsReload.addEventListener("click", () => loadReceipts());
  // A press outside closes the menu. It listens for the press starting, not for
  // the click that ends it: a click the page queued before the menu opened is
  // not a click away from it.
  document.addEventListener("pointerdown", (event) => {
    if (newMenu.hidden) return;
    if (newMenu.contains(event.target) || event.target === newButton) return;
    closeMenu();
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
  tasksFilter.querySelectorAll("button").forEach((button) => {
    button.addEventListener("click", () => {
      store.tasks = button.dataset.filter;
      saveStore();
      paintTasks();
    });
  });
  // Editing the box after Enter hides "buscando…" and old results at once and
  // invalidates any answer still in flight; the next Enter searches again.
  searchInput.addEventListener("input", () => {
    searchSeq += 1;
    searchResults.hidden = true;
    searchResults.textContent = "";
  });
  searchInput.addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      runSearch();
    } else if (event.key === "Escape") {
      event.preventDefault();
      clearSearch();
    } else if (event.key === "ArrowDown" && !searchResults.hidden) {
      // The results are a keyboard list too: the box hands over the focus.
      const first = searchResults.querySelector("button");
      if (first) {
        event.preventDefault();
        first.focus();
      }
    }
  });
  searchResults.addEventListener("keydown", (event) => {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") {
      if (event.key === "Escape") {
        event.preventDefault();
        clearSearch();
        searchInput.focus();
      }
      return;
    }
    const buttons = Array.from(searchResults.querySelectorAll("button"));
    const index = buttons.indexOf(document.activeElement);
    if (index < 0) return;
    const next = buttons[index + (event.key === "ArrowDown" ? 1 : -1)];
    if (next) {
      event.preventDefault();
      next.focus();
    }
  });
  newButton.addEventListener("click", () => {
    if (!caps.start) return;
    if (newMenu.hidden) openMenu();
    else closeMenu();
  });
  // xterm focuses itself when it attaches, and that focus is the terminal's:
  // the shortcuts step aside for it. While the menu is open the menu keeps the
  // focus, so a late auto-focus cannot leave it on the PTY.
  document.addEventListener("focusin", (event) => {
    const target = event.target;
    if (!target || !target.closest || !target.closest("#term")) return;
    if (!newMenu.hidden) focusMenu();
  });
  closeButton.addEventListener("click", () => closeActive());
}

async function init() {
  applyLayout();
  if (!caps.input) {
    termBanner.hidden = false;
    termBanner.textContent = "sólo lectura · reiniciá con --allow-input";
  }
  bind();
  await Promise.all([loadProjects(), loadBots(), loadEvidence()]);
  await loadGit();
  await loadGithub(false, true);
  await loadState();
  await loadReopen();
  // Once, at load: the poll never asks for receipts.
  await loadReceipts();
  tabs = tabsFromStore();
  const requested = params.get("session");
  if (requested) {
    if (tabs.includes(requested)) {
      current = requested;
    } else if (tabs.length < MAX_TABS) {
      tabs.push(requested);
      current = requested;
    }
  }
  if (!current) {
    current = tabs.includes(store.active) ? store.active : tabs[0] || null;
  }
  if (current) {
    activateTab(current);
    if (store.project) {
      const button = treeEl.querySelector(
        `button[data-project="${store.project}"]`,
      );
      if (button) button.click();
    }
  } else {
    activateTab(null);
    termEmpty.hidden = false;
  }
  applyGit();
  window.setInterval(poll, 5000);
}

/// Tabs from the store (migrated) or, on a first visit, the boot session.
function tabsFromStore() {
  const saved = store.tabs.filter((id) => typeof id === "string");
  if (saved.length) return saved.slice(0, MAX_TABS);
  if (boot.session) return [boot.session];
  return [];
}

init();
