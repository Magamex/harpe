"use strict";

const POLL_MS = 1500;

function cell(row, label, text) {
  const td = document.createElement("td");
  td.dataset.label = label;
  td.textContent = text;
  row.appendChild(td);
  return td;
}

function stateCell(row, session) {
  const td = cell(row, "estado", session.state || "—");
  const dot = document.createElement("span");
  dot.className = "dot";
  if (session.alive) dot.classList.add("alive");
  if (session.needs_decision) dot.classList.add("decision");
  else if (session.delegated) dot.classList.add("delegated");
  td.prepend(dot);
}

function sessionRow(session) {
  const row = document.createElement("tr");
  stateCell(row, session);
  cell(row, "panel", session.label || session.id8 || session.id);
  cell(row, "flujo", session.flow ? session.flow.state : "—");
  cell(row, "siguiente", session.flow ? session.flow.next : "—");
  const ack = cell(row, "ack", session.flow ? (session.flow.ack ? "ok" : "pendiente") : "no aplica");
  if (session.flow && !session.flow.ack) ack.classList.add("ack", "pending");
  return row;
}

function table(sessions) {
  const table = document.createElement("table");
  const head = document.createElement("thead");
  const headRow = document.createElement("tr");
  ["estado", "panel", "flujo", "siguiente", "ack"].forEach((name) => {
    const th = document.createElement("th");
    th.textContent = name;
    headRow.appendChild(th);
  });
  head.appendChild(headRow);
  table.appendChild(head);
  const body = document.createElement("tbody");
  sessions.forEach((session) => body.appendChild(sessionRow(session)));
  table.appendChild(body);
  return table;
}

function block(title, sessions) {
  const section = document.createElement("section");
  section.className = "tab";
  const heading = document.createElement("h3");
  heading.textContent = title;
  section.appendChild(heading);
  section.appendChild(table(sessions));
  return section;
}

function render(data) {
  const panels = document.getElementById("panels");
  panels.textContent = "";
  const workspaces = Array.isArray(data.workspaces) ? data.workspaces : [];
  workspaces.forEach((workspace) => {
    const section = document.createElement("section");
    section.className = "workspace";
    const heading = document.createElement("h2");
    heading.textContent = workspace.name;
    section.appendChild(heading);
    (workspace.tabs || []).forEach((tab) => {
      section.appendChild(block(tab.name, tab.sessions || []));
    });
    panels.appendChild(section);
  });
  const loose = Array.isArray(data.loose) ? data.loose : [];
  if (loose.length) {
    const section = document.createElement("section");
    section.className = "workspace";
    const heading = document.createElement("h2");
    heading.textContent = "sueltas";
    section.appendChild(heading);
    section.appendChild(block("sin grupo", loose));
    panels.appendChild(section);
  }
  if (!workspaces.length && !loose.length) {
    const empty = document.createElement("p");
    empty.className = "empty";
    empty.textContent = data.daemon && data.daemon.ok
      ? "sin sesiones"
      : "sin sesiones visibles; el daemon no responde";
    panels.appendChild(empty);
  }
  const total = workspaces.reduce((sum, workspace) => sum + (workspace.tabs || [])
    .reduce((tabs, tab) => tabs + (tab.sessions || []).length, 0), 0) + loose.length;
  document.getElementById("summary").textContent =
    `${total} panel(es) · ${data.pending || 0} pendiente(s)` +
    (data.truncated ? " · lista recortada" : "");
  const band = document.getElementById("daemon");
  const down = !data.daemon || !data.daemon.ok;
  band.hidden = !down;
  band.textContent = down
    ? `daemon no responde${data.daemon && data.daemon.error ? `: ${data.daemon.error}` : ""}`
    : "";
  document.getElementById("generated").textContent = data.generated_at
    ? `actualizado ${new Date(data.generated_at).toLocaleTimeString()}`
    : "";
}

async function poll() {
  try {
    const response = await fetch("/api/state", { credentials: "same-origin" });
    if (!response.ok) throw new Error(`http ${response.status}`);
    render(await response.json());
  } catch (error) {
    const band = document.getElementById("daemon");
    band.hidden = false;
    band.textContent = "daemon no responde";
  }
}

poll();
setInterval(poll, POLL_MS);
