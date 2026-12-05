"use strict";

const POLL_MS = 1500;
const COLUMNS = ["estado", "panel", "flujo", "siguiente", "diff", "routing", "acuse", "terminal"];

function cell(row, label, text, title) {
  const td = document.createElement("td");
  td.dataset.label = label;
  td.textContent = text;
  if (title) td.title = title;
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

function diffText(diff) {
  if (!diff) return { text: "—", title: "" };
  if (!diff.available) {
    return { text: "sin lectura", title: diff.error || "sin lectura" };
  }
  if (diff.files === 0 && diff.untracked === 0) {
    return { text: "sin diff", title: "" };
  }
  const files = diff.files + " archivo" + (diff.files === 1 ? "" : "s");
  let text = `+${diff.added} −${diff.removed} · ${files}`;
  if (diff.untracked > 0) text += ` · ${diff.untracked} suelto(s)`;
  if (diff.truncated) text += " · recortado";
  return { text, title: "" };
}

function routingText(routing) {
  if (!routing) return "—";
  if (!routing.provider) return `${routing.role} · sin proveedor`;
  return `${routing.role} · ${routing.provider.kind}/${routing.provider.model}`;
}

function linkCell(row, label, href, text) {
  const td = document.createElement("td");
  td.dataset.label = label;
  const link = document.createElement("a");
  link.href = href;
  link.textContent = text;
  td.appendChild(link);
  row.appendChild(td);
  return td;
}

function sessionRow(session) {
  const row = document.createElement("tr");
  stateCell(row, session);
  cell(row, "panel", session.label || session.id8 || session.id);
  cell(row, "flujo", session.flow ? session.flow.state : "—");
  cell(row, "siguiente", session.flow ? session.flow.next : "—");
  const diff = diffText(session.diff);
  cell(row, "diff", diff.text, diff.title);
  cell(row, "routing", routingText(session.routing));
  const ack = cell(
    row,
    "ack",
    session.flow ? (session.flow.ack ? "ok" : "pendiente") : "no aplica"
  );
  if (session.flow && !session.flow.ack) ack.classList.add("ack", "pending");
  linkCell(
    row,
    "terminal",
    `/terminal?session=${encodeURIComponent(session.id)}`,
    "abrir terminal"
  );
  return row;
}

function table(sessions) {
  const table = document.createElement("table");
  const head = document.createElement("thead");
  const headRow = document.createElement("tr");
  COLUMNS.forEach((name) => {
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

function place(item) {
  if (!item.workspace || !item.tab) return "sueltas";
  return `${item.workspace}/${item.tab}`;
}

function ageText(ms) {
  if (ms === null || ms === undefined) return "sin edad";
  return `hace ${Math.floor(ms / 1000)}s`;
}

function renderInbox(items) {
  const section = document.getElementById("inbox");
  const list = document.getElementById("inbox-list");
  list.textContent = "";
  document.getElementById("pending-count").textContent = String(items.length);
  section.hidden = items.length === 0;
  items.forEach((item) => {
    const li = document.createElement("li");
    const who = document.createElement("strong");
    who.textContent = item.label || item.id8 || item.id;
    li.appendChild(who);
    li.appendChild(document.createTextNode(
      ` · ${(item.reasons || []).join(", ")} · ${place(item)} · ${ageText(item.age_ms)}`
    ));
    list.appendChild(li);
  });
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
  renderInbox(Array.isArray(data.inbox) ? data.inbox : []);
  const total = workspaces.reduce((sum, workspace) => sum + (workspace.tabs || [])
    .reduce((tabs, tab) => tabs + (tab.sessions || []).length, 0), 0) + loose.length;
  document.getElementById("summary").textContent =
    `${total} panel(es)` +
    (data.truncated ? " · lista recortada" : "") +
    (data.partial ? ` · parcial (${data.partial_reason || "tope"})` : "");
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
