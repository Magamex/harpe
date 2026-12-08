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
const detectPanel = document.getElementById("detect-panel");
const detectList = document.getElementById("detect-list");
const detectResult = document.getElementById("detect-result");
const detectNote = document.getElementById("detect-note");
const botForm = document.getElementById("bot-form");
const botId = document.getElementById("bot-id");
const botName = document.getElementById("bot-name");
const botRole = document.getElementById("bot-role");
const botCommand = document.getElementById("bot-command");
const botCwd = document.getElementById("bot-cwd");
const botProvider = document.getElementById("bot-provider");
const botMemory = document.getElementById("bot-memory");
const botApply = document.getElementById("bot-apply");
const botClear = document.getElementById("bot-clear");
const botFormResult = document.getElementById("bot-form-result");
let editingBot = null;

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

function setBotFormResult(text, bad) {
  botFormResult.textContent = text || "";
  botFormResult.classList.toggle("bad", Boolean(bad));
}

// Mirrors compose_bot/edit_bot/remove_bot in serve/config.rs.
function parseBots(text) {
  let doc = null;
  try {
    doc = JSON.parse(text);
  } catch (_) {
    doc = null;
  }
  if (!doc || typeof doc !== "object" || Array.isArray(doc) || doc.schema !== "harpe-bots/v1") {
    return { schema: "harpe-bots/v1", bots: [] };
  }
  if (!Array.isArray(doc.bots)) doc.bots = [];
  return doc;
}

function botFromForm() {
  const cwd = botCwd.value.trim();
  const provider = botProvider.value.trim();
  return {
    id: botId.value.trim(),
    name: botName.value.trim(),
    role: botRole.value,
    command: botCommand.value.trim(),
    cwd: cwd ? cwd : null,
    provider: provider ? provider : null,
    memory: botMemory.checked,
  };
}

function composeBot(text, entry) {
  const doc = parseBots(text);
  if (doc.bots.some((bot) => bot.id === entry.id)) {
    throw new Error(`ya existe un bot con id ${entry.id}`);
  }
  doc.bots.push(entry);
  return doc;
}

function editBot(text, id, entry) {
  const doc = parseBots(text);
  const at = doc.bots.findIndex((bot) => bot.id === id);
  if (at < 0) throw new Error(`no existe el bot ${id}`);
  if (entry.id !== id && doc.bots.some((bot) => bot.id === entry.id)) {
    throw new Error(`ya existe un bot con id ${entry.id}`);
  }
  doc.bots[at] = entry;
  return doc;
}

function removeBot(text, id) {
  const doc = parseBots(text);
  const before = doc.bots.length;
  doc.bots = doc.bots.filter((bot) => bot.id !== id);
  if (doc.bots.length === before) throw new Error(`no existe el bot ${id}`);
  return doc;
}

async function validateBots(text) {
  const response = await fetch("/api/config/bots/validate", {
    method: "POST",
    credentials: "same-origin",
    headers: { "Content-Type": "application/json" },
    body: text,
  });
  if (!response.ok) throw new Error(`no se pudo validar: ${response.status}`);
  return response.json();
}

async function applyBot() {
  if (!allowWrite) return;
  let entry;
  let doc;
  try {
    entry = botFromForm();
    doc =
      editingBot === null
        ? composeBot(content.value, entry)
        : editBot(content.value, editingBot, entry);
  } catch (error) {
    setBotFormResult(error.message, true);
    return;
  }
  const text = JSON.stringify(doc, null, 2) + "\n";
  let result;
  try {
    result = await validateBots(text);
  } catch (error) {
    setBotFormResult(error.message, true);
    return;
  }
  if (!result.ok) {
    setBotFormResult(result.error || "el documento no es válido", true);
    return;
  }
  content.value = text;
  editingBot = entry.id;
  setDirty(true);
  setBotFormResult("revisá y guardá");
  setResult("revisá y guardá");
}

function loadBotIntoForm(id) {
  const doc = parseBots(content.value);
  const bot = doc.bots.find((item) => item.id === id);
  if (!bot) {
    setBotFormResult(`no está en el editor: ${id}`, true);
    return;
  }
  botId.value = bot.id || "";
  botName.value = bot.name || "";
  botRole.value = bot.role || "reviewer";
  botCommand.value = bot.command || "";
  botCwd.value = bot.cwd || "";
  botProvider.value = bot.provider || "";
  botMemory.checked = Boolean(bot.memory);
  editingBot = bot.id;
  setBotFormResult(`editando ${bot.id}`);
}

function clearBotForm() {
  editingBot = null;
  botForm.reset();
  setBotFormResult("");
}

async function removeBotFromText(id) {
  if (!allowWrite) return;
  let doc;
  try {
    doc = removeBot(content.value, id);
  } catch (error) {
    setBotFormResult(error.message, true);
    return;
  }
  const text = JSON.stringify(doc, null, 2) + "\n";
  let result;
  try {
    result = await validateBots(text);
  } catch (error) {
    setBotFormResult(error.message, true);
    return;
  }
  if (!result.ok) {
    setBotFormResult(result.error || "el documento no es válido", true);
    return;
  }
  content.value = text;
  if (editingBot === id) clearBotForm();
  setDirty(true);
  setResult("revisá y guardá");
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
    const edit = document.createElement("button");
    edit.type = "button";
    edit.textContent = "editar";
    edit.disabled = !allowWrite;
    edit.setAttribute("aria-label", `editar bot ${bot.id}`);
    edit.addEventListener("click", () => loadBotIntoForm(bot.id));
    item.appendChild(edit);
    const remove = document.createElement("button");
    remove.type = "button";
    remove.textContent = "quitar";
    remove.disabled = !allowWrite;
    remove.setAttribute("aria-label", `quitar bot ${bot.id}`);
    remove.addEventListener("click", () => removeBotFromText(bot.id));
    item.appendChild(remove);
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

function providerTemplate() {
  return { schema: "harpe-providers/v2", default: null, panels: {}, roles: {} };
}

// Mirrors compose_provider in serve/config.rs: keep the document and set
// `default` or `roles.<role>`; an unparsable textarea starts from the template.
function composeProvider(text, role, entry) {
  let doc = null;
  try {
    doc = JSON.parse(text);
  } catch (_) {
    doc = null;
  }
  if (!doc || typeof doc !== "object" || Array.isArray(doc)) doc = providerTemplate();
  if (!doc.roles || typeof doc.roles !== "object" || Array.isArray(doc.roles)) doc.roles = {};
  if (!doc.panels || typeof doc.panels !== "object" || Array.isArray(doc.panels)) doc.panels = {};
  const value = { kind: entry.runtime, model: entry.model, endpoint: entry.endpoint };
  if (role === "default") {
    doc.default = value;
  } else {
    doc.roles[role] = value;
  }
  return doc;
}

function applyProvider(role, entry) {
  if (!allowWrite) return;
  content.value = JSON.stringify(composeProvider(content.value, role, entry), null, 2) + "\n";
  updateWorkflowNote(content.value);
  setDirty(true);
  setResult(`revisá y guardá: ${role} = ${entry.model}`);
}

function setDetectResult(text, bad) {
  detectResult.textContent = text || "";
  detectResult.classList.toggle("bad", Boolean(bad));
}

function detectButton(label, role, entry) {
  const button = document.createElement("button");
  button.type = "button";
  button.textContent = label;
  button.disabled = !allowWrite;
  button.setAttribute("aria-label", `usar ${entry.model} como ${role}`);
  button.addEventListener("click", () => applyProvider(role, entry));
  return button;
}

function renderDetect(data, error) {
  detectList.textContent = "";
  if (error) {
    setDetectResult(error, true);
    return;
  }
  const runtimes = (data.runtimes || []).filter((item) => item.reachable);
  if (!runtimes.length) {
    setDetectResult("sin runtimes locales");
    return;
  }
  runtimes.forEach((runtime) => {
    const item = document.createElement("li");
    const head = document.createElement("span");
    head.className = "runtime";
    const models = runtime.models || [];
    head.textContent = `${runtime.runtime} ${runtime.endpoint} · ${models.length} modelo${models.length === 1 ? "" : "s"}`;
    item.appendChild(head);
    models.forEach((model) => {
      const row = document.createElement("div");
      row.className = "model";
      const name = document.createElement("span");
      name.textContent = model;
      row.appendChild(name);
      ["default", "worker", "reviewer"].forEach((role) => {
        const entry = { runtime: runtime.runtime, model, endpoint: runtime.endpoint };
        row.appendChild(detectButton(role, role, entry));
      });
      item.appendChild(row);
    });
    detectList.appendChild(item);
  });
  setDetectResult("");
}

async function loadDetect() {
  detectNote.hidden = allowWrite;
  detectList.textContent = "";
  setDetectResult("detectando…");
  try {
    const response = await fetch("/api/providers/detect", { credentials: "same-origin" });
    if (response.status === 401) {
      renderDetect({}, "sin token: abrí la URL impresa");
      return;
    }
    if (!response.ok) {
      renderDetect({}, `no se pudo detectar: ${response.status}`);
      return;
    }
    const data = await response.json();
    renderDetect(data, data.error || "");
  } catch (_) {
    renderDetect({}, "no se pudo leer /api/providers/detect");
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
  detectPanel.hidden = name !== "providers";
  loading = true;
  title.textContent = `${name}.json`;
  status.textContent = "";
  status.classList.remove("bad");
  setResult("");
  setDirty(false);
  editingBot = null;
  botForm.reset();
  setBotFormResult("");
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
    if (current === "providers") loadDetect();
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

botForm.addEventListener("submit", (event) => event.preventDefault());
botApply.addEventListener("click", applyBot);
botClear.addEventListener("click", clearBotForm);
if (!allowWrite) {
  botApply.disabled = true;
  botClear.disabled = true;
  [botId, botName, botRole, botCommand, botCwd, botProvider, botMemory].forEach((field) => {
    field.disabled = true;
  });
}

renderNav();
refreshStatuses();
if (!allowWrite) {
  showBanner("sólo lectura: reiniciá con --allow-write");
  saveButton.disabled = true;
}
select(current);
