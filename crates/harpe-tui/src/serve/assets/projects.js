"use strict";

const treeEl = document.getElementById("tree");
const linesEl = document.getElementById("lines");
const titleEl = document.getElementById("title");
const metaEl = document.getElementById("meta");
const stateEl = document.getElementById("state");
const warningsEl = document.getElementById("warnings");

function el(tag, text, className) {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  if (className) node.className = className;
  return node;
}

function setState(text) {
  stateEl.textContent = text || "";
}

function setMeta(text, bad) {
  metaEl.textContent = text || "";
  metaEl.classList.toggle("bad", Boolean(bad));
}

async function getJSON(url) {
  const response = await fetch(url, { credentials: "same-origin" });
  if (response.status === 401) throw new Error("sin token: abrí la URL impresa");
  const data = await response.json().catch(() => ({}));
  if (!response.ok) {
    throw new Error(data.detail || data.error || `HTTP ${response.status}`);
  }
  return data;
}

function childList(item) {
  let list = item.querySelector("ul");
  if (!list) {
    list = el("ul");
    item.appendChild(list);
  }
  return list;
}

function renderProjects(data) {
  const projects = data.projects || [];
  treeEl.textContent = "";
  const list = el("ul");
  projects.forEach((project) => {
    const item = el("li");
    const button = el("button", project.name, "dir");
    button.title = project.root;
    button.addEventListener("click", () => toggleProject(project, item, button));
    item.appendChild(button);
    list.appendChild(item);
  });
  if (!projects.length) list.appendChild(el("li", "sin proyectos", "empty"));
  treeEl.appendChild(list);
  const warnings = data.warnings || [];
  warningsEl.hidden = !warnings.length;
  warningsEl.textContent = warnings.join(" · ");
}

async function toggleProject(project, item, button) {
  const open = button.classList.toggle("open");
  const list = childList(item);
  list.hidden = !open;
  if (open && !list.childElementCount) {
    await loadDir(project, "", list);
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
    if (entry.dir) {
      button.addEventListener("click", async () => {
        const open = button.classList.toggle("open");
        const sub = childList(item);
        sub.hidden = !open;
        if (open && !sub.childElementCount) {
          await loadDir(project, entry.path, sub);
        }
      });
    } else {
      button.addEventListener("click", () => openFile(project, entry));
    }
    item.appendChild(button);
    list.appendChild(item);
  });
  if (!entries.length) list.appendChild(el("li", "vacío", "empty"));
}

async function openFile(project, entry) {
  titleEl.textContent = entry.path;
  setMeta("cargando…");
  linesEl.textContent = "";
  try {
    const query = `project=${encodeURIComponent(project.id)}&path=${encodeURIComponent(entry.path)}`;
    const data = await getJSON(`/api/file?${query}`);
    if (data.binary) {
      setMeta(`binario · ${data.size} bytes`);
      linesEl.appendChild(el("div", "archivo binario: no se muestra", "empty"));
      return;
    }
    setMeta(`${data.size} bytes`);
    const lines = (data.content || "").split("\n");
    if (lines.length && lines[lines.length - 1] === "") lines.pop();
    lines.forEach((line, index) => {
      const row = el("div", undefined, "line");
      row.appendChild(el("span", String(index + 1), "num"));
      row.appendChild(el("span", line, "text"));
      linesEl.appendChild(row);
    });
    if (!lines.length) linesEl.appendChild(el("div", "(vacío)", "empty"));
  } catch (error) {
    setMeta(error.message, true);
  }
}

async function load() {
  setState("cargando…");
  try {
    renderProjects(await getJSON("/api/projects"));
    setState("");
  } catch (error) {
    setState(error.message);
  }
}

document.getElementById("refresh").addEventListener("click", () => {
  titleEl.textContent = "sin archivo";
  setMeta("");
  linesEl.textContent = "";
  load();
});

load();
