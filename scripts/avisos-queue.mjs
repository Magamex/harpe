#!/usr/bin/env node
// Harness de la cola de avisos de /home sin navegador: `Notification` y el
// reloj son falsos, así que se prueba el mismo `avisos.js` que sirve la página.
//
// Casos:
//   (a) dos bloqueos dentro del cooldown: el segundo espera y suena después.
//   (b) apagar los avisos antes del flush: no suena.
//   (b2) apagar y volver a prender: la cola quedó vacía por el toggle real.
//   (c) una fila acusada antes del flush: no suena.
//   (d) una fila que sale y vuelve: vuelve a avisar.
//
// Sale 0 si pasan los cinco casos; 1 si alguno falla.

import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.resolve(HERE, "..");
const require = createRequire(import.meta.url);
const modulo = require(
  path.join(REPO, "crates", "harpe-tui", "src", "serve", "assets", "avisos.js"),
);
const { createAvisos } = modulo;

let failures = 0;

function check(name, ok, detail) {
  if (ok) {
    console.log(`  OK  ${name}${detail ? ` (${detail})` : ""}`);
  } else {
    console.log(`FAIL  ${name}${detail ? ` (${detail})` : ""}`);
    failures += 1;
  }
}

function row(id, reasons = ["acuse"]) {
  return { id, reasons, age_ms: null };
}

/// One `avisos.js` instance with a fake clock, a fake `Notification` and the
/// same deps the page injects.
function harness(start = 1_000) {
  let clock = start;
  let enabled = true;
  const notifs = [];
  const titles = [];
  const avisos = createAvisos({
    now: () => clock,
    notify: (text) => {
      notifs.push(text);
      return true;
    },
    setTitle: (n) => titles.push(n),
    getEnabled: () => enabled,
  });
  return {
    notifs,
    titles,
    at(t) {
      clock = t;
      return this;
    },
    update(rows, t) {
      if (t !== undefined) clock = t;
      avisos.update(rows);
      return this;
    },
    setEnabled(value) {
      enabled = value;
      return this;
    },
    clearPending() {
      avisos.clearPending();
      return this;
    },
  };
}

// (a) Dos bloqueos dentro del cooldown: el segundo no suena enseguida y sí
// después de los 10 s, con la fila todavía en la bandeja.
{
  const h = harness();
  h.update([row("s1")], 1_000);
  check("a-primero", h.notifs.length === 1, `${h.notifs.length} aviso(s)`);
  h.update([row("s1"), row("s2")], 5_000);
  check("a-espera", h.notifs.length === 1, `${h.notifs.length} aviso(s) a los 4 s`);
  h.update([row("s1"), row("s2")], 12_000);
  check("a-dos", h.notifs.length === 2, `${h.notifs.length} avisos`);
  check(
    "a-texto",
    h.notifs.every((text) => text.startsWith("bandeja · ") && text.length <= 120),
    h.notifs.join(" | "),
  );
}

// (b) Apagar los avisos antes del flush: lo encolado no suena, y la fila
// tampoco re-avisa mientras el switch esté apagado.
{
  const h = harness();
  h.update([row("s1")], 1_000);
  h.update([row("s1"), row("s2")], 4_000);
  h.setEnabled(false);
  h.clearPending();
  h.update([row("s1"), row("s2")], 12_000);
  check("b-sin-aviso", h.notifs.length === 1, `${h.notifs.length} aviso(s)`);
}

// (b2) El caso que delata un `clearPending` vacío: encolar con el switch
// encendido, apagarlo (el toggle real de la página, `home.js:1444`), volver a
// prenderlo y pasar el cooldown con la fila todavía en la bandeja. Si la cola
// no se hubiera vaciado, el flush de los 12 s sonaría.
{
  const h = harness();
  h.update([row("s1")], 1_000);
  h.update([row("s1"), row("s2")], 4_000);
  h.setEnabled(false);
  h.clearPending();
  h.setEnabled(true);
  h.update([row("s1"), row("s2")], 12_000);
  check("b2-cola-vacia", h.notifs.length === 1, `${h.notifs.length} aviso(s)`);
}

// (c) Una fila acusada antes del flush: no suena.
{
  const h = harness();
  h.update([row("s1")], 1_000);
  h.update([row("s1"), row("s2")], 4_000);
  h.update([row("s1")], 12_000);
  check("c-sin-aviso", h.notifs.length === 1, `${h.notifs.length} aviso(s)`);
}

// (d) Una fila que sale y vuelve: el Set de vistas se poda y vuelve a avisar.
{
  const h = harness();
  h.update([row("s1")], 1_000);
  h.update([], 5_000);
  h.update([row("s1")], 12_000);
  check("d-reavisa", h.notifs.length === 2, `${h.notifs.length} avisos`);
}

if (failures > 0) {
  console.log(`AVISOS FALLÓ: ${failures} caso(s)`);
  process.exit(1);
}
console.log("AVISOS OK: 5 casos");
process.exit(0);
