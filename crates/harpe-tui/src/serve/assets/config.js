"use strict";

const NAMES = ["profile", "providers", "review", "checks", "commands", "workflow", "bots"];
const allowWrite = document.body.dataset.allowWrite === "true";
const allowStart = document.body.dataset.allowStart === "true";
const banner = document.getElementById("banner");
const stateEl = document.getElementById("state");
const title = document.getElementById("title");
const status = document.getElementById("status");
const content = document.getElementById("content");
const result = document.getElementById("result");
const saveButton = document.getElementById("save");
const templateButton = document.getElementById("template");
const nav = document.getElementById("sections");
const note = document.getElementById("note");
const botsPanel = document.getElementById("bots-panel");
const botsList = document.getElementById("bots-list");
const botsResult = document.getElementById("bots-result");

const TEMPLATES = {
  profile: { schema: "harpe-profile/v1", project: "equilibrado", panels: {} },
  providers: { schema: "harpe-providers/v2", default: null, panels: {}, roles: {} },
  review: { schema: "harpe-review/v1", rules: [] },
  checks: { checks: [], findings: [] },
  commands: { schema: "harpe-commands/v1", commands: [] },
  workflow: {
    schema: "harpe-workflow-config/v1",
    gates: {
      permission: true,
      decision_pending: true,
      failed_receipt: true,
      evidence_stale: true,
      evidence_missing: true,
      ack_required: true,
    },
    labels: {
      decide: "decidir",
      verify: "verificar",
      deliver: "entregar",
      continue: "continuar",
    },
    commands: {},
  },
  bots: { schema: "harpe-bots/v1", bots: [] },
};

let current = "profile";
let dirty = false;
let statuses = {};
let loading = false;
const started = {};

function showBanner(text) {
  banner.hidden = !text;
  banner.textContent = text || "";
}

function setResult(text, bad) {
  result.textContent = text || "";
  result.classList.toggle("bad", Boolean(bad));
}

function setDirty(value) {
  dirty = value;
  saveButton.disabled = !allowWrite || !dirty;
}

function updateWorkflowNote(text) {
  let show = false;
  if (current === "workflow" && text) {
    try {
      const parsed = JSON.parse(text);
      show = Boolean(parsed && parsed.gates && parsed.gates.ack_required === false);
    } catch (_) {
      show = false;
    }
  }
  note.hidden = !show;
  note.textContent = show ? "RDD: acuse no exigido" : "";
}

function setBotsResult(text, bad) {
  botsResult.textContent = text || "";
  botsResult.classList.toggle("bad", Boolean(bad));
}

function botTerminalLink(id) {
  const link = document.createElement("a");
  link.href = `/terminal?session=${encodeURIComponent(id)}`;
  link.textContent = "abrir terminal";
  return link;
}

function renderBots(bots, error) {
  botsList.textContent = "";
  bots.forEach((bot) => {
    const item = document.createElement("li");
    const label = document.createElement("span");
    label.textContent = `${bot.id} · ${bot.name} · ${bot.role}`;
    item.appendChild(label);
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = "iniciar";
    button.disabled = !allowStart;
    button.setAttribute("aria-label", `iniciar bot ${bot.id}`);
    button.addEventListener("click", () => startBot(bot.id, button));
    item.appendChild(button);
    if (started[bot.id]) item.appendChild(botTerminalLink(started[bot.id]));
    botsList.appendChild(item);
  });
  setBotsResult(error || (bots.length ? "" : "no hay bots declarados"), Boolean(error));
}

async function loadBots() {
  try {
    const response = await fetch("/api/bots", { credentials: "same-origin" });
    if (response.status === 401) {
      renderBots([], "sin token: abrí la URL impresa");
      return;
    }
    if (!response.ok) {
      renderBots([], `no se pudo leer: ${response.status}`);
      return;
    }
    const data = await response.json();
    renderBots(data.bots || [], data.error || "");
  } catch (_) {
    renderBots([], "no se pudo leer /api/bots");
  }
}

async function startBot(id, button) {
  if (!allowStart) return;
  button.disabled = true;
  setBotsResult(`iniciando ${id}…`);
  try {
    const response = await fetch(`/api/bots/${encodeURIComponent(id)}/start`, {
      method: "POST",
      credentials: "same-origin",
      headers: { "Content-Type": "application/json" },
      body: "{}",
    });
    const data = await response.json().catch(() => ({}));
    if (!response.ok) {
      const detail = data.detail || data.error || `HTTP ${response.status}`;
      setBotsResult(`no se inició: ${detail}`, true);
      button.disabled = !allowStart;
      return;
    }
    const session = data.id || "";
    started[id] = session;
    await loadBots();
    setBotsResult(`bot iniciado: ${id}`);
  } catch (_) {
    setBotsResult("no se pudo iniciar el bot", true);
    button.disabled = !allowStart;
  }
}

function renderNav() {
  nav.textContent = "";
  NAMES.forEach((name) => {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = `${name}.json`;
    button.setAttribute("aria-current", name === current ? "true" : "false");
    const meta = statuses[name] || { exists: false, valid: true };
    const small = document.createElement("small");
    small.textContent = !meta.exists ? "no existe" : meta.valid ? "válido" : "inválido";
    if (meta.exists && !meta.valid) small.classList.add("bad");
    button.appendChild(small);
    button.addEventListener("click", () => select(name));
    nav.appendChild(button);
  });
}

function confirmDiscard() {
  if (!dirty) return true;
  return window.confirm("hay cambios sin guardar; ¿descartarlos?");
}

async function refreshStatuses() {
  try {
    const response = await fetch("/api/state", { credentials: "same-origin" });
    if (!response.ok) return;
    const data = await response.json();
    statuses = {};
    (data.config || []).forEach((item) => { statuses[item.name] = item; });
    renderNav();
  } catch (_) {}
}

async function select(name) {
  if (!confirmDiscard()) return;
  current = name;
  botsPanel.hidden = name !== "bots";
  loading = true;
  title.textContent = `${name}.json`;
  status.textContent = "";
  status.classList.remove("bad");
  setResult("");
  setDirty(false);
  renderNav();
  try {
    const response = await fetch(`/api/config/${name}`, { credentials: "same-origin" });
    if (response.status === 401) {
      setResult("sin token: abrí la URL impresa", true);
      content.value = "";
      return;
    }
    if (!response.ok) {
      setResult(`no se pudo leer: ${response.status}`, true);
      content.value = "";
      return;
    }
    const data = await response.json();
    content.value = data.exists ? data.content : JSON.stringify(TEMPLATES[name], null, 2) + "\n";
    updateWorkflowNote(content.value);
    botsPanel.hidden = current !== "bots";
    if (current === "bots") loadBots();
    status.textContent = !data.exists ? "no existe" : data.valid ? "válido" : "inválido";
    status.classList.toggle("bad", data.exists && !data.valid);
    templateButton.disabled = data.exists;
    if (!data.exists) setResult("no existe; podés crear la plantilla mínima");
  } catch (_) {
    setResult("no se pudo leer el archivo", true);
  } finally {
    loading = false;
    if (!allowWrite) setDirty(false);
  }
}

content.addEventListener("input", () => {
  if (!loading) setDirty(true);
  updateWorkflowNote(content.value);
});

document.getElementById("validate").addEventListener("click", () => {
  try {
    JSON.parse(content.value);
    setResult("JSON válido (sintaxis); el servidor valida el esquema al guardar");
  } catch (error) {
    setResult(`JSON inválido: ${error.message}`, true);
  }
});

templateButton.addEventListener("click", () => {
  content.value = JSON.stringify(TEMPLATES[current], null, 2) + "\n";
  updateWorkflowNote(content.value);
  setDirty(true);
  setResult("plantilla mínima cargada; revisá y guardá");
});

saveButton.addEventListener("click", async () => {
  if (!allowWrite) return;
  try {
    JSON.parse(content.value);
  } catch (error) {
    setResult(`JSON inválido: ${error.message}`, true);
    content.focus();
    return;
  }
  saveButton.disabled = true;
  setResult("guardando…");
  try {
    const response = await fetch(`/api/config/${current}`, {
      method: "PUT",
      credentials: "same-origin",
      headers: { "Content-Type": "application/json" },
      body: content.value,
    });
    const data = await response.json().catch(() => ({}));
    if (!response.ok) {
      const detail = data.detail || data.error || `HTTP ${response.status}`;
      setResult(`no se guardó: ${detail}`, true);
      setDirty(true);
      return;
    }
    setResult(`guardado (${data.bytes || content.value.length} bytes)`);
    setDirty(false);
    templateButton.disabled = false;
    await refreshStatuses();
    if (current === "bots") await loadBots();
  } catch (_) {
    setResult("no se pudo guardar", true);
    setDirty(true);
  }
});

window.addEventListener("beforeunload", (event) => {
  if (!dirty) return;
  event.preventDefault();
  event.returnValue = "";
});

renderNav();
refreshStatuses();
if (!allowWrite) {
  showBanner("sólo lectura: reiniciá con --allow-write");
  saveButton.disabled = true;
}
select(current);
