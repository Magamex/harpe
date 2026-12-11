#!/usr/bin/env node
// Harness de la cola de avisos de /home sin navegador: `Notification` y el
// reloj son falsos, así que se prueba el mismo `avisos.js` que sirve la página.
//
// Casos de la bandeja:
//   (a) dos bloqueos dentro del cooldown: el segundo espera y suena después.
//   (a2) dos motivos en el mismo flush: un solo aviso combinado.
//   (b) apagar los avisos antes del flush: no suena.
//   (b2) apagar y volver a prender: la cola quedó vacía por el toggle real.
//   (c) una fila acusada antes del flush: no suena.
//   (d) una fila que sale y vuelve: vuelve a avisar.
//
// Casos del PR del proyecto:
//   (p1) `prime` no avisa y el primer cambio sí.
//   (p2) un cambio de conteo con el mismo `checks.state` avisa; y de fallar a
//        ok también.
//   (p3) otro número de PR avisa; `sin PR` avisa en los dos sentidos.
//   (p4) un error transitorio no avisa ni pisa la firma; la vuelta a `ok` con
//        la misma firma no re-avisa, y un cambio real después sí.
//   (p5) cooldown compartido: bandeja y PR no suenan dentro de los mismos 10 s.
//   (p6) un cambio de revisión avisa (cambios pedidos y de vuelta aprobado).
//   (p7) apagar con un cambio de PR encolado: al volver a prender, no suena.
//   (p8) `sin remoto` no dispara un falso "PR apareció", ni al volver ni como
//        primer estado del proyecto.
//
// Sale 0 si pasan todos los casos; 1 si alguno falla.

import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.resolve(HERE, "..");
const require = createRequire(import.meta.url);
const modulo = require(
  path.join(REPO, "crates", "harpe-tui", "src", "serve", "assets", "avisos.js"),
);
const { createAvisos, createPrAvisos, rowKey } = modulo;

let failures = 0;
let cases = 0;

function check(name, ok, detail) {
  cases += 1;
  if (ok) {
    console.log(`  OK  ${name}${detail ? ` (${detail})` : ""}`);
  } else {
    console.log(`FAIL  ${name}${detail ? ` (${detail})` : ""}`);
    failures += 1;
  }
}

// ---------------------------------------------------------------------------
// Bandeja
// ---------------------------------------------------------------------------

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
    keyOf: rowKey,
    textOf: (_entrada, rows) => {
      const reasons = [...new Set(rows.flatMap((item) => item.reasons || []))];
      return `bandeja · ${reasons.join(", ") || "pendiente"}`;
    },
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

// (a2) Dos motivos distintos que entran en el mismo flush: un solo aviso, con
// los motivos combinados como en 0.29.
{
  const h = harness();
  h.update([row("s1", ["permiso"]), row("s2", ["acuse"])], 1_000);
  check(
    "a2-combina",
    h.notifs.length === 1 && h.notifs[0] === "bandeja · permiso, acuse",
    h.notifs.join(" | ") || "sin avisos",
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
// encendido, apagarlo (el toggle real de la página, `home.js`), volver a
// prenderlo y pasar el cooldown con la fila todavía en la bandeja.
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

// ---------------------------------------------------------------------------
// PR del proyecto
// ---------------------------------------------------------------------------

/// One `/api/github` row for project `id`, with or without an open PR.
function prRow(id, number, checks, options = {}) {
  const counts = options.counts || {};
  return {
    id,
    state: options.state || "ok",
    pull: number
      ? {
          number,
          draft: Boolean(options.draft),
          review: options.review === undefined ? "aprobado" : options.review,
          checks: {
            state: checks,
            ok: counts.ok === undefined ? 1 : counts.ok,
            fail: counts.fail === undefined ? (checks === "fail" ? 1 : 0) : counts.fail,
            pending: counts.pending || 0,
            skip: counts.skip || 0,
            total: counts.total === undefined ? 1 : counts.total,
            truncated: false,
          },
        }
      : null,
  };
}

function answer(projects, gated = false) {
  return { gated, projects };
}

/// The PR queue with a fake clock and a shared-cooldown slot.
function prHarness(start = 1_000) {
  let clock = start;
  let enabled = true;
  const notifs = [];
  const cooldown = { at: Number.NEGATIVE_INFINITY };
  const pr = createPrAvisos({
    now: () => clock,
    notify: (text) => {
      notifs.push(text);
      return true;
    },
    getEnabled: () => enabled,
    projectName: (id) => id,
    cooldown,
  });
  return {
    notifs,
    pr,
    cooldown,
    at(t) {
      clock = t;
      return this;
    },
    setEnabled(value) {
      enabled = value;
      return this;
    },
  };
}

// (p1) `prime` no avisa: la primera respuesta sólo siembra, y el primer cambio
// (los checks pasan a fallar) suena una vez, con checks y revisión.
{
  const h = prHarness();
  h.pr.feed(answer([prRow("p", 12, "ok")]));
  check("p1-prime", h.notifs.length === 0, `${h.notifs.length} aviso(s) tras prime`);
  h.at(11_000).pr.feed(answer([prRow("p", 12, "fail")]));
  check(
    "p1-cambio",
    h.notifs.length === 1 && h.notifs[0] === "p · PR #12 · checks fallan · aprobado",
    h.notifs.join(" | ") || "sin avisos",
  );
}

// (p2) El mismo `checks.state` con otro conteo (3 → 5 ok) avisa; y de fallar a
// ok también (el inverso de AC-3).
{
  const h = prHarness();
  h.pr.feed(answer([prRow("p", 12, "ok", { counts: { ok: 3, total: 3 } })]));
  h.at(11_000).pr.feed(
    answer([prRow("p", 12, "ok", { counts: { ok: 5, total: 5 } })]),
  );
  check("p2-conteo", h.notifs.length === 1, h.notifs.join(" | ") || "sin avisos");
  h.at(22_000).pr.feed(answer([prRow("p", 12, "fail", { counts: { ok: 0, fail: 1 } })]));
  h.at(33_000).pr.feed(answer([prRow("p", 12, "ok", { counts: { ok: 1, total: 1 } })]));
  check(
    "p2-vuelta",
    h.notifs.length === 3 && h.notifs[2] === "p · PR #12 · checks ok · aprobado",
    h.notifs.join(" | "),
  );
}

// (p3) Otro número de PR avisa; `sin PR` avisa en los dos sentidos.
{
  const h = prHarness();
  h.pr.feed(answer([prRow("p", 12, "ok")]));
  h.at(11_000).pr.feed(answer([prRow("p", 13, "ok")]));
  check("p3-numero", h.notifs.length === 1, h.notifs.join(" | ") || "sin avisos");
  h.at(22_000).pr.feed(answer([prRow("p", 0, "none")]));
  check(
    "p3-sin-pr",
    h.notifs.length === 2 && h.notifs[1] === "p · sin PR",
    h.notifs.join(" | "),
  );
  h.at(33_000).pr.feed(answer([prRow("p", 14, "ok")]));
  check("p3-vuelve", h.notifs.length === 3, h.notifs.join(" | ") || "sin avisos");
}

// (p4) Un error transitorio no avisa ni pisa la firma; la vuelta a `ok` con la
// misma firma no re-avisa, y un cambio real después sí.
{
  const h = prHarness();
  h.pr.feed(answer([prRow("p", 12, "ok")]));
  h.at(6_000).pr.feed(answer([{ id: "p", state: "rate", pull: null }]));
  h.at(11_000).pr.feed(answer([prRow("p", 12, "ok")]));
  check("p4-transitorio", h.notifs.length === 0, h.notifs.join(" | ") || "sin avisos");
  h.at(22_000).pr.feed(answer([prRow("p", 13, "ok")]));
  check("p4-cambio", h.notifs.length === 1, h.notifs.join(" | ") || "sin avisos");
}

// (p5) Cooldown compartido: un aviso de bandeja y uno de PR no suenan dentro
// de los mismos 10 s.
{
  let clock = 1_000;
  const notifs = [];
  const cooldown = { at: Number.NEGATIVE_INFINITY };
  const notify = (text) => {
    notifs.push(text);
    return true;
  };
  const inbox = createAvisos({
    now: () => clock,
    notify,
    getEnabled: () => true,
    keyOf: rowKey,
    textOf: (_row, rows) => `bandeja · ${(rows[0].reasons || []).join(", ")}`,
    cooldown,
  });
  const pr = createPrAvisos({
    now: () => clock,
    notify,
    getEnabled: () => true,
    projectName: (id) => id,
    cooldown,
  });
  inbox.update([row("s1")]);
  pr.feed(answer([prRow("p", 12, "ok")]));
  clock = 2_000;
  pr.feed(answer([prRow("p", 13, "ok")]));
  check(
    "p5-mismo-cooldown",
    notifs.length === 1,
    `${notifs.length} aviso(s) a los 1 s del primero`,
  );
  clock = 12_000;
  pr.feed(answer([prRow("p", 13, "ok")]));
  check("p5-despues", notifs.length === 2, notifs.join(" | "));
}

// (p6) Un cambio de revisión avisa, aunque los checks no cambien.
{
  const h = prHarness();
  h.pr.feed(answer([prRow("p", 12, "ok", { review: "sin revisión" })]));
  h.at(11_000).pr.feed(
    answer([prRow("p", 12, "ok", { review: "cambios pedidos" })]),
  );
  check(
    "p6-revision",
    h.notifs.length === 1 && h.notifs[0] === "p · PR #12 · checks ok · cambios pedidos",
    h.notifs.join(" | ") || "sin avisos",
  );
  h.at(22_000).pr.feed(answer([prRow("p", 12, "ok", { review: "aprobado" })]));
  check(
    "p6-vuelta",
    h.notifs.length === 2 && h.notifs[1] === "p · PR #12 · checks ok · aprobado",
    h.notifs.join(" | "),
  );
}

// (p7) Apagar con un cambio de PR encolado y volver a prender: la cola queda
// vacía y no suena (es el toggle real llamando `clearPending`). El primer
// aviso ya sonó, así que el segundo queda dentro del cooldown.
{
  const h = prHarness();
  h.pr.feed(answer([prRow("p", 12, "ok")]));
  h.at(11_000).pr.feed(answer([prRow("p", 13, "ok")]));
  check("p7-primero", h.notifs.length === 1, h.notifs.join(" | ") || "sin avisos");
  h.at(14_000).pr.feed(answer([prRow("p", 14, "ok")]));
  h.setEnabled(false);
  h.pr.clearPending();
  h.setEnabled(true);
  h.at(25_000).pr.feed(answer([prRow("p", 14, "ok")]));
  check("p7-apagado", h.notifs.length === 1, h.notifs.join(" | ") || "sin avisos");
}

// (p8) `sin remoto` es transitorio: la vuelta con la misma firma no avisa, y
// un proyecto cuyo primer estado no es de PR se siembra sin avisar.
{
  const h = prHarness();
  h.pr.feed(answer([prRow("p", 12, "ok")]));
  h.at(6_000).pr.feed(answer([{ id: "p", state: "sin remoto", pull: null }]));
  h.at(11_000).pr.feed(answer([prRow("p", 12, "ok")]));
  check("p8-sin-remoto", h.notifs.length === 0, h.notifs.join(" | ") || "sin avisos");

  const first = prHarness();
  first.pr.feed(answer([{ id: "q", state: "sin gh", pull: null }]));
  first.at(11_000).pr.feed(answer([prRow("q", 12, "ok")]));
  check(
    "p8-primero",
    first.notifs.length === 0,
    first.notifs.join(" | ") || "sin avisos",
  );
}

// (p9) Un texto que pasa de 120 se corta con puntos suspensivos y no queda
// nada pendiente por el recorte: el siguiente flush no repite.
{
  const long = "p".repeat(100);
  const h = prHarness();
  h.pr.feed(answer([prRow(long, 12, "ok")]));
  h.at(11_000).pr.feed(answer([prRow(long, 13, "ok")]));
  const text = h.notifs[0] || "";
  check(
    "p9-recorte",
    h.notifs.length === 1 && text.length <= 120 && text.endsWith("…"),
    `${text.length} caracteres`,
  );
  h.at(22_000).pr.feed(answer([prRow(long, 13, "ok")]));
  check("p9-nada-pendiente", h.notifs.length === 1, `${h.notifs.length} aviso(s)`);
}

if (failures > 0) {
  console.log(`AVISOS FALLÓ: ${failures} caso(s)`);
  process.exit(1);
}
console.log(`AVISOS OK: ${cases} casos`);
process.exit(0);
