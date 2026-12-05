"use strict";

// Floating layers over a base terminal. Geometry is fractions of the canvas;
// only localStorage persists (schema harpe-web-layout/v1). No file writes, no
// eval, no external URLs. The page has its own CSP with `style-src 'self'
// 'unsafe-inline'` because some engines block CSSOM geometry; scripts stay
// 'self'. Drag/resize are verified by hand, not by Rust tests.
const STORAGE_KEY = "harpe.workspace.v1";
const SCHEMA = "harpe-web-layout/v1";
const MAX_LAYERS = 6;
const MIN_SIZE = 0.2;
const Z_MIN = 1;
const Z_MAX = 999;

const allowInput = document.body.dataset.allowInput === "true";
const allowResize = document.body.dataset.allowResize === "true";
const canvas = document.getElementById("canvas");
const layersBox = document.getElementById("layers");
const minimizedBox = document.getElementById("minimized");
const layerSelect = document.getElementById("layer-select");
const statusEl = document.getElementById("status");
const banner = document.getElementById("banner");

let sessions = [];
let commands = [];
let commandsError = null;
let layers = [];
let base = null;
let baseClient = null;
let focused = null;
let zoomed = null;
let saveTimer = null;
let missingNotice = "";
let workflowNotice = "";
let lastWorkflowNotice = "";
let formOpen = null;
let commandSignature = "";

function setStatus(text) { statusEl.textContent = text; }
function showBanner(text) { banner.hidden = !text; banner.textContent = text || ""; }

function clamp(value, low, high) {
  return Math.min(high, Math.max(low, value));
}

function clampBounds(raw) {
  const x = clamp(Number(raw.x) || 0, 0, 1);
  const y = clamp(Number(raw.y) || 0, 0, 1);
  const w = clamp(Number(raw.w) || MIN_SIZE, MIN_SIZE, 1);
  const h = clamp(Number(raw.h) || MIN_SIZE, MIN_SIZE, 1);
  return { x: clamp(x, 0, 1 - w), y: clamp(y, 0, 1 - h), w, h };
}

function loadStored() {
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) return { base: "", layers: [], focus: "" };
    const value = JSON.parse(raw);
    if (!value || value.schema !== SCHEMA) return { base: "", layers: [], focus: "" };
    const base = typeof value.base === "string" && value.base.length <= 64 ? value.base : "";
    const focus = typeof value.focus === "string" && value.focus.length <= 64 ? value.focus : "";
    const seen = new Set();
    const layers = [];
    (Array.isArray(value.layers) ? value.layers : []).slice(0, MAX_LAYERS).forEach((item) => {
      if (!item || typeof item.session !== "string" || !item.session || item.session.length > 64) return;
      if (seen.has(item.session)) return;
      seen.add(item.session);
      layers.push({
        session: item.session,
        bounds: clampBounds(item.bounds || {}),
        z: clamp(Number(item.z) || 1, Z_MIN, Z_MAX),
        min: Boolean(item.min),
      });
    });
    return { base, layers, focus };
  } catch (_) {
    return { base: "", layers: [], focus: "" };
  }
}

function saveNow() {
  const payload = {
    schema: SCHEMA,
    base,
    layers: layers.map((layer) => ({
      session: layer.session,
      bounds: layer.bounds,
      z: layer.z,
      min: layer.min,
    })),
    focus: focused ? focused.session : "",
    saved_at: Date.now(),
  };
  try { window.localStorage.setItem(STORAGE_KEY, JSON.stringify(payload)); } catch (_) {}
}

function save() {
  if (saveTimer !== null) clearTimeout(saveTimer);
  saveTimer = setTimeout(() => { saveTimer = null; saveNow(); }, 250);
}

function flatten(data) {
  const out = [];
  (data.workspaces || []).forEach((workspace) =>
    (workspace.tabs || []).forEach((tab) => out.push(...(tab.sessions || []))));
  out.push(...(data.loose || []));
  return out;
}

function findSession(id) {
  return sessions.find((session) => session.id === id) || null;
}

function displayName(id) {
  const session = findSession(id);
  if (!session) return id.slice(0, 8);
  const label = session.label || session.id8 || session.id;
  const repeats = sessions.filter(
    (item) => (item.label || item.id8 || item.id) === label
  ).length;
  return repeats > 1 ? `${label} · ${session.id8 || id.slice(0, 8)}` : label;
}

function liveSessions() {
  return sessions.filter((session) => session.alive !== false);
}

function firstSession() {
  const first = liveSessions()[0];
  return first ? first.id : "";
}

function mountBase(id) {
  if (baseClient) baseClient.destroy();
  base = id;
  document.getElementById("base-label").textContent = id ? `base · ${displayName(id)}` : "workspace";
  if (!id) {
    setStatus("sin sesión");
    return;
  }
  baseClient = new window.HarpeTerminal({
    container: document.getElementById("base-terminal"),
    session: id,
    allowInput,
    allowResize,
    onStatus: (text) => setStatus(`base · ${text}`),
    onBanner: showBanner,
    onCommandError: (reason) => { showBanner(reason); setStatus(`base · error de comando`); },
  });
  baseClient.connect();
}

function selectOptions(selected, own) {
  const select = document.createElement("select");
  const used = new Set(
    layers.filter((layer) => layer !== own).map((layer) => layer.session)
  );
  liveSessions()
    .filter((session) => !used.has(session.id) || session.id === selected)
    .forEach((session) => {
      const option = document.createElement("option");
      option.value = session.id;
      option.textContent = displayName(session.id);
      option.selected = session.id === selected;
      select.appendChild(option);
    });
  return select;
}

function newLayer(session) {
  if (layers.length >= MAX_LAYERS) {
    showBanner(`máximo de ${MAX_LAYERS} capas`);
    return null;
  }
  if (!session || !findSession(session)) {
    showBanner("la sesión ya no está");
    return null;
  }
  if (layers.some((layer) => layer.session === session)) {
    showBanner("esa sesión ya está en otra capa");
    return null;
  }
  const maxZ = layers.reduce((max, layer) => Math.max(max, layer.z), 0);
  const layer = {
    session,
    bounds: { x: 0.25, y: 0.3, w: 0.5, h: 0.4 },
    z: clamp(maxZ + 1, Z_MIN, Z_MAX),
    min: false,
    el: null,
    client: null,
  };
  layers.push(layer);
  renderLayer(layer);
  focusLayer(layer);
  save();
  return layer;
}

function renderLayer(layer) {
  if (!findSession(layer.session)) return;
  const el = document.createElement("section");
  el.className = "layer";
  el.setAttribute("role", "group");
  el.setAttribute("aria-label", `capa: ${displayName(layer.session)}`);
  el.dataset.session = layer.session;
  el.style.left = `${layer.bounds.x * 100}%`;
  el.style.top = `${layer.bounds.y * 100}%`;
  el.style.width = `${layer.bounds.w * 100}%`;
  el.style.height = `${layer.bounds.h * 100}%`;
  el.style.zIndex = String(layer.z);
  if (layer.min) el.classList.add("minimized");

  const head = document.createElement("div");
  head.className = "layer-head";
  head.tabIndex = 0;
  const title = document.createElement("strong");
  title.textContent = displayName(layer.session);
  head.appendChild(title);

  const select = selectOptions(layer.session, layer);
  select.setAttribute("aria-label", `sesión de la capa ${displayName(layer.session)}`);
  select.addEventListener("change", () => {
    const other = layers.find(
      (item) => item !== layer && item.session === select.value
    );
    if (other) {
      showBanner("esa sesión ya está en otra capa");
      select.value = layer.session;
      return;
    }
    layer.session = select.value;
    title.textContent = displayName(layer.session);
    el.setAttribute("aria-label", `capa: ${displayName(layer.session)}`);
    head.setAttribute("aria-label", `capa: ${displayName(layer.session)}`);
    if (layer.client) layer.client.setSession(layer.session);
    save();
  });
  head.appendChild(select);

  const actions = [
    ["subir", "↑", () => raise(layer)],
    ["bajar", "↓", () => lower(layer)],
    ["minimizar", "—", () => minimize(layer)],
    ["zoom", "⤢", () => zoomLayer(layer)],
    ["reintentar", "↻", () => { if (layer.client) layer.client.connect(); }],
    ["cerrar", "×", () => closeLayer(layer)],
  ];
  actions.forEach(([name, glyph, action]) => {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = glyph;
    button.setAttribute("aria-label", `${name} capa ${displayName(layer.session)}`);
    button.addEventListener("click", (event) => { event.stopPropagation(); action(); });
    head.appendChild(button);
  });

  head.addEventListener("pointerdown", (event) => focusLayer(layer));
  head.addEventListener("keydown", (event) => keyboard(layer, event));
  el.appendChild(head);

  const body = document.createElement("div");
  body.className = "layer-body";
  body.addEventListener("pointerdown", () => focusLayer(layer));
  el.appendChild(body);

  const handle = document.createElement("div");
  handle.className = "resize";
  handle.setAttribute("aria-hidden", "true");
  el.appendChild(handle);

  dragAndResize(layer, el, head, handle);
  layersBox.appendChild(el);
  layer.el = el;
  layer.select = select;

  layer.client = new window.HarpeTerminal({
    container: body,
    session: layer.session,
    allowInput,
    allowResize,
    onStatus: (text) => setStatus(`${displayName(layer.session)} · ${text}`),
    onBanner: showBanner,
    onCommandError: (reason) => { showBanner(reason); setStatus(`${displayName(layer.session)} · error de comando`); },
  });
  layer.client.connect();
  refreshMobileSelect();
}

function dragAndResize(layer, el, head, handle) {
  const start = (event, mode) => {
    if (event.button !== 0) return;
    if (event.target.closest("button, select, a, input, textarea")) return;
    if (window.matchMedia("(max-width: 720px)").matches) return;
    const rect = canvas.getBoundingClientRect();
    const origin = { x: event.clientX, y: event.clientY, bounds: { ...layer.bounds } };
    const target = mode === "move" ? head : handle;
    target.setPointerCapture(event.pointerId);
    const move = (moveEvent) => {
      const dx = (moveEvent.clientX - origin.x) / rect.width;
      const dy = (moveEvent.clientY - origin.y) / rect.height;
      if (mode === "move") {
        layer.bounds.x = clamp(origin.bounds.x + dx, 0, 1 - layer.bounds.w);
        layer.bounds.y = clamp(origin.bounds.y + dy, 0, 1 - layer.bounds.h);
      } else {
        layer.bounds.w = clamp(origin.bounds.w + dx, MIN_SIZE, 1 - layer.bounds.x);
        layer.bounds.h = clamp(origin.bounds.h + dy, MIN_SIZE, 1 - layer.bounds.y);
      }
      paintLayer(layer);
    };
    const up = () => {
      target.removeEventListener("pointermove", move);
      target.removeEventListener("pointerup", up);
      target.removeEventListener("pointercancel", up);
      if (layer.client) layer.client.applyFit(true);
      save();
    };
    target.addEventListener("pointermove", move);
    target.addEventListener("pointerup", up);
    target.addEventListener("pointercancel", up);
    event.preventDefault();
  };
  head.addEventListener("pointerdown", (event) => start(event, "move"));
  handle.addEventListener("pointerdown", (event) => start(event, "resize"));
}

function paintLayer(layer) {
  if (!layer.el) return;
  layer.el.style.left = `${layer.bounds.x * 100}%`;
  layer.el.style.top = `${layer.bounds.y * 100}%`;
  layer.el.style.width = `${layer.bounds.w * 100}%`;
  layer.el.style.height = `${layer.bounds.h * 100}%`;
  layer.el.style.zIndex = String(layer.z);
  if (layer.client) layer.client.applyFit(false);
}

function focusLayer(layer) {
  if (!layer || layer.min || !layer.el) return;
  const maxZ = layers.reduce((max, item) => Math.max(max, item.z), 0);
  layer.z = clamp(maxZ + 1, Z_MIN, Z_MAX);
  layers.forEach((item) => {
    if (!item.el) return;
    item.el.classList.toggle("focused", item === layer);
    item.el.style.zIndex = String(item.z);
  });
  focused = layer;
  renderCommands();
  save();
}

function raise(layer) {
  const ordered = layers.filter((item) => item.el).sort((a, b) => a.z - b.z);
  const index = ordered.indexOf(layer);
  if (index < 0 || index === ordered.length - 1) return;
  const other = ordered[index + 1];
  [layer.z, other.z] = [other.z, layer.z];
  paintLayer(layer);
  paintLayer(other);
  save();
}

function lower(layer) {
  const ordered = layers.filter((item) => item.el).sort((a, b) => a.z - b.z);
  const index = ordered.indexOf(layer);
  if (index <= 0) return;
  const other = ordered[index - 1];
  [layer.z, other.z] = [other.z, layer.z];
  paintLayer(layer);
  paintLayer(other);
  save();
}

function minimize(layer) {
  layer.min = true;
  if (layer.el) layer.el.classList.add("minimized");
  if (focused === layer) focused = null;
  renderMinimized();
  renderCommands();
  save();
}

function restore(layer) {
  layer.min = false;
  if (layer.el) layer.el.classList.remove("minimized");
  focusLayer(layer);
  if (layer.client) layer.client.applyFit(true);
  renderMinimized();
  save();
}

function closeLayer(layer) {
  if (layer.client) layer.client.destroy();
  if (layer.el) layer.el.remove();
  layers = layers.filter((item) => item !== layer);
  if (focused === layer) focused = null;
  if (zoomed === layer) zoomed = null;
  renderMinimized();
  renderCommands();
  refreshMobileSelect();
  save();
}

function zoomLayer(layer) {
  if (!layer || !layer.el) return;
  document.querySelectorAll(".layer.zoom").forEach((el) => el.classList.remove("zoom"));
  if (zoomed === layer) {
    zoomed = null;
    layer.el.classList.remove("zoom");
    layers.forEach((item) => { if (item.el && item !== layer && !item.min) item.el.style.display = ""; });
    layer.client.applyFit(true);
    return;
  }
  zoomed = layer;
  layer.el.classList.add("zoom");
  layers.forEach((item) => {
    if (item.el && item !== layer) item.el.style.display = "none";
  });
  focusLayer(layer);
  layer.client.applyFit(true);
}

function keyboard(layer, event) {
  const step = event.shiftKey ? 0.05 : 0.01;
  let handled = true;
  if (event.altKey) {
    if (event.key === "ArrowRight") layer.bounds.w = clamp(layer.bounds.w + step, MIN_SIZE, 1 - layer.bounds.x);
    else if (event.key === "ArrowLeft") layer.bounds.w = clamp(layer.bounds.w - step, MIN_SIZE, 1 - layer.bounds.x);
    else if (event.key === "ArrowDown") layer.bounds.h = clamp(layer.bounds.h + step, MIN_SIZE, 1 - layer.bounds.y);
    else if (event.key === "ArrowUp") layer.bounds.h = clamp(layer.bounds.h - step, MIN_SIZE, 1 - layer.bounds.y);
    else handled = false;
  } else if (event.key === "ArrowRight") layer.bounds.x = clamp(layer.bounds.x + step, 0, 1 - layer.bounds.w);
  else if (event.key === "ArrowLeft") layer.bounds.x = clamp(layer.bounds.x - step, 0, 1 - layer.bounds.w);
  else if (event.key === "ArrowDown") layer.bounds.y = clamp(layer.bounds.y + step, 0, 1 - layer.bounds.h);
  else if (event.key === "ArrowUp") layer.bounds.y = clamp(layer.bounds.y - step, 0, 1 - layer.bounds.h);
  else handled = false;
  if (handled) {
    event.preventDefault();
    paintLayer(layer);
    if (layer.client) layer.client.applyFit(true);
    save();
  }
}

function renderMinimized() {
  minimizedBox.textContent = "";
  const minimized = layers.filter((layer) => layer.min && layer.el);
  minimizedBox.hidden = minimized.length === 0;
  minimized.forEach((layer) => {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = `${displayName(layer.session)} · minimizada`;
    button.setAttribute("aria-selected", focused === layer ? "true" : "false");
    button.addEventListener("click", () => restore(layer));
    minimizedBox.appendChild(button);
  });
}

function refreshMobileSelect() {
  layerSelect.textContent = "";
  layers.filter((layer) => layer.el).forEach((layer) => {
    const option = document.createElement("option");
    option.value = layer.session;
    option.textContent = displayName(layer.session);
    option.selected = focused === layer;
    layerSelect.appendChild(option);
  });
  layerSelect.hidden = layers.length === 0;
}

layerSelect.addEventListener("change", () => {
  const layer = layers.find((item) => item.session === layerSelect.value);
  if (layer) {
    if (layer.min) restore(layer);
    else focusLayer(layer);
  }
});

function commandsSignature() {
  return JSON.stringify({
    session: focused ? focused.session : "",
    min: focused ? focused.min : false,
    input: allowInput,
    error: commandsError || "",
    commands: commands.map((command) => [
      command.id,
      command.name,
      (command.variables || []).map((variable) => variable.name),
    ]),
  });
}

function refreshCommands() {
  if (formOpen && focused === formOpen.layer && !focused.min) return;
  const signature = commandsSignature();
  if (signature === commandSignature) return;
  renderCommands(true);
}

function renderCommands(force) {
  const box = document.getElementById("commands");
  const title = document.getElementById("commands-title");
  if (formOpen && focused !== formOpen.layer) formOpen = null;
  if (formOpen) return;
  const signature = commandsSignature();
  if (!force && signature === commandSignature) return;
  commandSignature = signature;
  box.textContent = "";
  if (commandsError) {
    title.textContent = "comandos → inválido";
    const note = document.createElement("p");
    note.className = "hint";
    note.textContent = `commands.json inválido: ${commandsError}`;
    box.appendChild(note);
    return;
  }
  if (!focused || focused.min || !focused.el) {
    title.textContent = "comandos → sin capa";
    const note = document.createElement("p");
    note.className = "hint";
    note.textContent = "enfocá una capa para usar comandos";
    box.appendChild(note);
    return;
  }
  title.textContent = `comandos → ${displayName(focused.session)}`;
  if (!commands.length) {
    const note = document.createElement("p");
    note.className = "hint";
    note.textContent = "sin comandos · creá uno con harpe commands add";
    box.appendChild(note);
    return;
  }
  commands.forEach((command) => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "command";
    button.textContent = command.name;
    button.title = command.description || "";
    button.disabled = !allowInput;
    button.addEventListener("click", () => commandForm(command));
    box.appendChild(button);
  });
}

function commandForm(command) {
  const box = document.getElementById("commands");
  const layer = focused;
  if (!layer || !layer.client) return;
  box.textContent = "";
  formOpen = { layer };
  const form = document.createElement("div");
  form.className = "command-form";
  const values = {};
  (command.variables || []).forEach((variable) => {
    const label = document.createElement("label");
    label.textContent = variable.name + (variable.required ? " *" : "");
    const input = document.createElement("input");
    input.value = variable.default || "";
    input.addEventListener("input", () => { values[variable.name] = input.value; });
    values[variable.name] = input.value;
    label.appendChild(input);
    form.appendChild(label);
  });
  const send = document.createElement("button");
  send.type = "button";
  send.textContent = "enviar";
  send.disabled = !allowInput;
  let confirming = false;
  send.addEventListener("click", () => {
    if (!confirming) {
      confirming = true;
      send.textContent = `¿enviar a ${displayName(layer.session)}?`;
      return;
    }
    layer.client.sendCommand(command.id, values);
    formOpen = null;
    commandSignature = "";
    renderCommands(true);
    setStatus("enviado");
    confirming = false;
    send.textContent = "enviar";
  });
  form.appendChild(send);
  const cancel = document.createElement("button");
  cancel.type = "button";
  cancel.textContent = "cancelar";
  cancel.addEventListener("click", () => {
    formOpen = null;
    commandSignature = "";
    renderCommands(true);
  });
  form.appendChild(cancel);
  box.appendChild(form);
}

document.addEventListener("keydown", (event) => {
  if (event.key === "Escape" && zoomed) {
    const layer = zoomed;
    zoomed = null;
    if (layer.el) layer.el.classList.remove("zoom");
    layers.forEach((item) => { if (item.el) item.el.style.display = ""; });
    if (layer.client) layer.client.applyFit(true);
    event.preventDefault();
  }
});

document.getElementById("new-layer").addEventListener("click", () => {
  const used = new Set(layers.map((layer) => layer.session));
  const candidates = [];
  if (focused && !focused.min) candidates.push(focused.session);
  if (base) candidates.push(base);
  liveSessions().forEach((session) => candidates.push(session.id));
  const free = candidates.find(
    (id) => id && findSession(id) && !used.has(id)
  );
  if (!free) {
    showBanner("sin sesión libre para otra capa");
    return;
  }
  newLayer(free);
});

async function loadState() {
  try {
    const response = await fetch("/api/state", { credentials: "same-origin" });
    if (!response.ok) return false;
    const data = await response.json();
    sessions = flatten(data);
    commands = data.commands || [];
    commandsError = data.commands_error || null;
    workflowNotice = data.workflow_error ? `workflow.json: ${data.workflow_error}` : "";
    return true;
  } catch (_) {
    setStatus("daemon no responde");
    return false;
  }
}

function refreshLayerSelects() {
  layers.forEach((layer) => {
    if (!layer.el || !layer.select) return;
    const value = layer.session;
    const select = layer.select;
    select.textContent = "";
    const used = new Set(
      layers.filter((item) => item !== layer).map((item) => item.session)
    );
    liveSessions()
      .filter((session) => !used.has(session.id) || session.id === value)
      .forEach((session) => {
        const option = document.createElement("option");
        option.value = session.id;
        option.textContent = displayName(session.id);
        option.selected = session.id === value;
        select.appendChild(option);
      });
    const title = layer.el.querySelector("strong");
    if (title) title.textContent = displayName(value);
    layer.el.setAttribute("aria-label", `capa: ${displayName(value)}`);
  });
}

async function poll() {
  await loadState();
  layers
    .filter((layer) => !layer.el && findSession(layer.session))
    .forEach((layer) => renderLayer(layer));
  if (base && !findSession(base)) {
    const first = liveSessions()[0];
    if (first) {
      mountBase(first.id);
      showBanner("la base anterior ya no está; se usó la primera sesión");
    }
  }
  refreshLayerSelects();
  const missing = layers.filter((layer) => !findSession(layer.session)).length;
  if (missing) {
    missingNotice = `${missing} ${missing === 1 ? "capa" : "capas"} sin sesión`;
    showBanner(missingNotice);
  } else if (missingNotice) {
    missingNotice = "";
    showBanner("");
  } else if (workflowNotice) {
    showBanner(workflowNotice);
  } else if (lastWorkflowNotice) {
    showBanner("");
  }
  lastWorkflowNotice = workflowNotice;
  renderMinimized();
  refreshMobileSelect();
  refreshCommands();
  document.getElementById("base-label").textContent = base
    ? `base · ${displayName(base)}`
    : "workspace";
}

async function boot() {
  const stored = loadStored();
  await loadState();
  const query = new URLSearchParams(window.location.search).get("session") || "";
  let target = query || stored.base || "";
  let warning = "";
  if (target && !findSession(target)) {
    warning = query
      ? "la sesión pedida no está; se usó la primera sesión"
      : "la base anterior ya no está; se usó la primera sesión";
    target = "";
  }
  const chosen = target || firstSession();
  if (chosen) mountBase(chosen);
  else setStatus("sin sesión");
  stored.layers.forEach((model) => {
    const layer = { ...model, el: null, client: null };
    layers.push(layer);
    if (findSession(layer.session)) renderLayer(layer);
  });
  const restoredFocus = layers.find((layer) => layer.el && layer.session === stored.focus);
  if (restoredFocus) focusLayer(restoredFocus);
  renderMinimized();
  renderCommands();
  refreshMobileSelect();
  if (warning) showBanner(warning);
  setInterval(poll, 1500);
}

boot();
