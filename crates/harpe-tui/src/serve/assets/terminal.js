"use strict";

const params = new URLSearchParams(window.location.search);
const session = params.get("session") || "";
const allowInput = document.body.dataset.allowInput === "true";
const allowResize = document.body.dataset.allowResize === "true";
const statusEl = document.getElementById("status");
const banner = document.getElementById("banner");

function setStatus(text) {
  statusEl.textContent = text;
}
function showBanner(text) {
  banner.hidden = !text;
  banner.textContent = text || "";
}

const client = new window.HarpeTerminal({
  container: document.getElementById("terminal"),
  session,
  allowInput,
  allowResize,
  onStatus: setStatus,
  onBanner: showBanner,
  onCommandError: (reason) => {
    showBanner(reason);
    setStatus("error de comando");
  },
});

document.getElementById("attach").addEventListener("click", () => client.connect());
document.getElementById("detach").addEventListener("click", () => client.detach());
document.getElementById("reconnect").addEventListener("click", () => {
  client.attempts = 0;
  client.connect();
});
document.getElementById("focus").addEventListener("click", () => client.focus());

let currentLabel = "";
let currentCommand = null;

function place(item) {
  if (!item.workspace || !item.tab) return "sueltas";
  return `${item.workspace}/${item.tab}`;
}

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
    currentLabel = (all.find((item) => item.id === session) || {}).label || session;
    renderCommands(data.commands || [], data.commands_error);
  } catch (_) {}
}

function renderCommands(commands, error) {
  const box = document.getElementById("commands");
  box.textContent = "";
  if (error) {
    const note = document.createElement("p");
    note.className = "hint";
    note.textContent = `commands.json inválido: ${error}`;
    box.appendChild(note);
    return;
  }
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
    button.addEventListener("click", () => showCommand(command));
    box.appendChild(button);
  });
}

function showCommand(command) {
  const box = document.getElementById("commands");
  box.textContent = "";
  currentCommand = command;
  const form = document.createElement("div");
  form.className = "command-form";
  const title = document.createElement("strong");
  title.textContent = command.name;
  form.appendChild(title);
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
  const sendButton = document.createElement("button");
  sendButton.type = "button";
  sendButton.textContent = "enviar";
  sendButton.disabled = !allowInput;
  let confirming = false;
  sendButton.addEventListener("click", () => {
    if (!confirming) {
      confirming = true;
      sendButton.textContent = `¿enviar a ${currentLabel || "la sesión"}?`;
      return;
    }
    client.sendCommand(command.id, values);
    setStatus("enviado");
    confirming = false;
    sendButton.textContent = "enviar";
  });
  form.appendChild(sendButton);
  const cancel = document.createElement("button");
  cancel.type = "button";
  cancel.textContent = "cancelar";
  cancel.addEventListener("click", () => sessions());
  form.appendChild(cancel);
  box.appendChild(form);
}

sessions();
client.connect();
