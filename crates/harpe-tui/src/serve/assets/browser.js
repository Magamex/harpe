"use strict";

const list = document.getElementById("list");
const empty = document.getElementById("empty");
const status = document.getElementById("status");

function setStatus(text) {
  status.textContent = text || "";
}

function id8(candidate) {
  return candidate ? candidate.slice(0, 8) : "-";
}

function evidenceLink(name, label) {
  const link = document.createElement("a");
  link.href = `/evidence/browser/${encodeURIComponent(name)}`;
  link.textContent = label;
  return link;
}

function render(rows) {
  list.textContent = "";
  empty.hidden = rows.length > 0;
  rows.forEach((evidence) => {
    const item = document.createElement("li");
    const row = document.createElement("div");
    row.className = "row";

    const state = document.createElement("span");
    state.className = `state ${evidence.ok ? "ok" : "bad"}`;
    state.textContent = evidence.ok ? "ok" : "fallo";
    row.appendChild(state);

    const date = document.createElement("span");
    date.className = "meta";
    date.textContent = evidence.at;
    row.appendChild(date);

    const host = document.createElement("span");
    host.className = "meta";
    host.textContent = evidence.host || "sin host";
    row.appendChild(host);

    const candidate = document.createElement("span");
    candidate.className = "meta";
    candidate.textContent = `candidato ${id8(evidence.candidate)}`;
    row.appendChild(candidate);

    const stale = document.createElement("span");
    stale.className = "meta";
    stale.textContent = evidence.stale ? "stale" : "vigente";
    row.appendChild(stale);
    item.appendChild(row);

    const links = document.createElement("div");
    links.className = "links";
    links.appendChild(evidenceLink(evidence.file, "JSON"));
    if (evidence.screenshot) {
      links.appendChild(evidenceLink(evidence.screenshot, "PNG"));
    }
    item.appendChild(links);

    if (Array.isArray(evidence.problems) && evidence.problems.length) {
      const problem = document.createElement("p");
      problem.className = "problem";
      problem.textContent = evidence.problems[0];
      item.appendChild(problem);
    }
    list.appendChild(item);
  });
}

async function load() {
  try {
    const response = await fetch("/api/browser", { credentials: "same-origin" });
    if (response.status === 401) {
      setStatus("sin token: abrí la URL impresa");
      empty.hidden = false;
      return;
    }
    if (!response.ok) {
      setStatus(`no se pudo leer: ${response.status}`);
      empty.hidden = false;
      return;
    }
    const data = await response.json();
    render(Array.isArray(data.evidence) ? data.evidence : []);
    setStatus("");
  } catch (_) {
    setStatus("no se pudo leer /api/browser");
    empty.hidden = false;
  }
}

load();
