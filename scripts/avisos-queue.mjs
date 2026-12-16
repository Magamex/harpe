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
const { createAvisos, createIssueAvisos, createPrAvisos, rowKey } = modulo;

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

// ---------------------------------------------------------------------------
// Issues del proyecto
// ---------------------------------------------------------------------------

function issueNode(number, state, times = {}) {
  return {
    number,
    state,
    createdAt: times.createdAt ?? null,
    closedAt: times.closedAt ?? null,
    updatedAt: times.updatedAt ?? null,
  };
}

function issueRow(id, recent, options = {}) {
  return {
    id,
    state: options.state || "ok",
    issues_error: options.issuesError ?? null,
    issues_recent: recent,
  };
}

function issueAnswer(projects, gated = false) {
  return { gated, projects };
}

/// The issue queue with a fake clock and a shared-cooldown slot.
function issueHarness(start = 1_000) {
  let clock = start;
  let enabled = true;
  const notifs = [];
  const cooldown = { at: Number.NEGATIVE_INFINITY };
  const issue = createIssueAvisos({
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
    issue,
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

// (i1) La primera respuesta siembra sin avisar; un issue nuevo después del
// máximo de la ventana avisa con el número y la palabra `nuevo`.
{
  const h = issueHarness(1_000);
  h.issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(40, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T10:00:00Z",
        }),
      ]),
    ]),
  );
  check("i1-prime", h.notifs.length === 0, `${h.notifs.length} aviso(s) tras prime`);
  h.at(11_000).issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(41, "OPEN", {
          createdAt: "2026-12-15T11:00:00Z",
          updatedAt: "2026-12-15T11:00:00Z",
        }),
        issueNode(40, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T10:00:00Z",
        }),
      ]),
    ]),
  );
  check(
    "i1-nuevo",
    h.notifs.length === 1 && h.notifs[0] === "p · issue #41 · nuevo",
    h.notifs.join(" | ") || "sin avisos",
  );
}

// (i2) Un cierre conocido (previo OPEN) avisa; un issue desconocido avisa
// sólo si su closedAt es posterior al máximo del último snapshot bueno.
{
  const h = issueHarness(1_000);
  h.issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(40, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T10:00:00Z",
        }),
      ]),
    ]),
  );
  h.at(11_000).issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(40, "CLOSED", {
          createdAt: "2026-12-15T09:00:00Z",
          closedAt: "2026-12-15T11:00:00Z",
          updatedAt: "2026-12-15T11:00:00Z",
        }),
      ]),
    ]),
  );
  check(
    "i2-conocido",
    h.notifs.length === 1 && h.notifs[0] === "p · issue #40 · cerró",
    h.notifs.join(" | ") || "sin avisos",
  );
  h.at(22_000).issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(40, "CLOSED", {
          createdAt: "2026-12-15T09:00:00Z",
          closedAt: "2026-12-15T11:00:00Z",
          updatedAt: "2026-12-15T11:00:00Z",
        }),
        issueNode(50, "CLOSED", {
          createdAt: "2026-12-15T10:30:00Z",
          closedAt: "2026-12-15T11:30:00Z",
          updatedAt: "2026-12-15T11:30:00Z",
        }),
      ]),
    ]),
  );
  check(
    "i2-desconocido",
    h.notifs.length === 2 && h.notifs[1] === "p · issue #50 · cerró",
    h.notifs.join(" | ") || "sin avisos",
  );
}

// (i3) Un issue que estaba CLOSED y vuelve OPEN avisa `reabrió`.
{
  const h = issueHarness(1_000);
  h.issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(40, "CLOSED", {
          createdAt: "2026-12-15T09:00:00Z",
          closedAt: "2026-12-15T10:00:00Z",
          updatedAt: "2026-12-15T10:00:00Z",
        }),
      ]),
    ]),
  );
  check("i3-prime", h.notifs.length === 0, `${h.notifs.length} aviso(s) tras prime`);
  h.at(11_000).issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(40, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T11:00:00Z",
        }),
      ]),
    ]),
  );
  check(
    "i3-reabrio",
    h.notifs.length === 1 && h.notifs[0] === "p · issue #40 · reabrió",
    h.notifs.join(" | ") || "sin avisos",
  );
}

// (i4) Ruido: un OPEN conocido actualizado, un CLOSED conocido actualizado y
// un OPEN desconocido con createdAt <= max no avisan.
{
  const h = issueHarness(1_000);
  h.issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(40, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T10:00:00Z",
        }),
        issueNode(41, "CLOSED", {
          createdAt: "2026-12-15T08:00:00Z",
          closedAt: "2026-12-15T09:30:00Z",
          updatedAt: "2026-12-15T10:00:00Z",
        }),
      ]),
    ]),
  );
  h.at(11_000).issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(40, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T11:00:00Z",
        }),
        issueNode(41, "CLOSED", {
          createdAt: "2026-12-15T08:00:00Z",
          closedAt: "2026-12-15T09:30:00Z",
          updatedAt: "2026-12-15T11:00:00Z",
        }),
        issueNode(43, "OPEN", {
          createdAt: "2026-12-15T08:00:00Z",
          updatedAt: "2026-12-15T11:00:00Z",
        }),
      ]),
    ]),
  );
  check("i4-conocidos", h.notifs.length === 0, h.notifs.join(" | ") || "sin avisos");
  h.at(22_000).issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(40, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T11:00:00Z",
        }),
        issueNode(41, "CLOSED", {
          createdAt: "2026-12-15T08:00:00Z",
          closedAt: "2026-12-15T09:30:00Z",
          updatedAt: "2026-12-15T11:00:00Z",
        }),
        issueNode(44, "OPEN", {
          createdAt: "2026-12-15T11:00:00Z",
          updatedAt: "2026-12-15T22:00:00Z",
        }),
      ]),
    ]),
  );
  check("i4-viejo", h.notifs.length === 0, h.notifs.join(" | ") || "sin avisos");
}

// (i5) Varios eventos en un snapshot: un solo notify con líneas únicas, OPEN
// primero (nuevo/reabrió en orden de nodos) y luego CLOSED (cerró), sin
// repetirse en el feed siguiente.
{
  const h = issueHarness(1_000);
  h.issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(1, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T10:00:00Z",
        }),
        issueNode(2, "CLOSED", {
          createdAt: "2026-12-15T08:00:00Z",
          closedAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T10:00:00Z",
        }),
      ]),
    ]),
  );
  const snapshot = issueAnswer([
    issueRow("p", [
      issueNode(1, "CLOSED", {
        createdAt: "2026-12-15T09:00:00Z",
        closedAt: "2026-12-15T11:00:00Z",
        updatedAt: "2026-12-15T11:00:00Z",
      }),
      issueNode(4, "OPEN", {
        createdAt: "2026-12-15T11:00:00Z",
        updatedAt: "2026-12-15T11:00:00Z",
      }),
      issueNode(5, "CLOSED", {
        createdAt: "2026-12-15T10:00:00Z",
        closedAt: "2026-12-15T11:00:00Z",
        updatedAt: "2026-12-15T11:00:00Z",
      }),
      issueNode(2, "OPEN", {
        createdAt: "2026-12-15T08:00:00Z",
        updatedAt: "2026-12-15T11:00:00Z",
      }),
    ]),
  ]);
  h.at(11_000).issue.feed(snapshot);
  const expected = [
    "p · issue #4 · nuevo",
    "p · issue #2 · reabrió",
    "p · issue #1 · cerró",
    "p · issue #5 · cerró",
  ].join("\n");
  check(
    "i5-un-snapshot",
    h.notifs.length === 1 && h.notifs[0] === expected,
    h.notifs.join(" | ") || "sin avisos",
  );
  h.at(22_000).issue.feed(snapshot);
  check(
    "i5-sin-repetir",
    h.notifs.length === 1,
    `${h.notifs.length} aviso(s) en el feed siguiente`,
  );
}

// (i6) Un issue que sale de la ventana no avisa; issues_error o un transitorio
// no pisan el estado, y al recuperar el delta real se avisa una sola vez.
{
  const h = issueHarness(1_000);
  h.issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(1, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T10:00:00Z",
        }),
        issueNode(2, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T10:00:00Z",
        }),
      ]),
    ]),
  );
  h.at(11_000).issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(1, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T11:00:00Z",
        }),
      ]),
    ]),
  );
  h.at(12_000).issue.feed(
    issueAnswer([issueRow("p", [], { issuesError: "rate" })]),
  );
  h.at(13_000).issue.feed(
    issueAnswer([
      issueRow(
        "p",
        [
          issueNode(99, "CLOSED", {
            closedAt: "2026-12-15T12:00:00Z",
            updatedAt: "2026-12-15T12:00:00Z",
          }),
        ],
        { state: "rate" },
      ),
    ]),
  );
  check(
    "i6-ventana-transitorio",
    h.notifs.length === 0,
    h.notifs.join(" | ") || "sin avisos",
  );
  const recovered = issueAnswer([
    issueRow("p", [
      issueNode(2, "CLOSED", {
        createdAt: "2026-12-15T09:00:00Z",
        closedAt: "2026-12-15T14:00:00Z",
        updatedAt: "2026-12-15T14:00:00Z",
      }),
      issueNode(1, "OPEN", {
        createdAt: "2026-12-15T09:00:00Z",
        updatedAt: "2026-12-15T14:00:00Z",
      }),
    ]),
  ]);
  h.at(14_000).issue.feed(recovered);
  h.at(25_000).issue.feed(recovered);
  check(
    "i6-recupera",
    h.notifs.length === 1 && h.notifs[0] === "p · issue #2 · cerró",
    h.notifs.join(" | ") || "sin avisos",
  );
}

// (i7) Todos los transitorios de PR_UNAVAILABLE (y row.state != ok) no avisan
// ni pisan el baseline; gated:true re-baseline, descarta pendientes y el
// primer feed habilitado no avisa.
{
  const h = issueHarness(1_000);
  h.issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(1, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T10:00:00Z",
        }),
      ]),
    ]),
  );
  const unavailable = [
    "deadline",
    "rate",
    "sin gh",
    "sin sesión",
    "sin permiso",
    "error",
    "sin repo",
    "sin remoto",
  ];
  let at = 2_000;
  for (const state of unavailable) {
    at += 100;
    h.at(at).issue.feed(
      issueAnswer([
        issueRow(
          "p",
          [
            issueNode(99, "CLOSED", {
              closedAt: "2026-12-15T12:00:00Z",
              updatedAt: "2026-12-15T12:00:00Z",
            }),
          ],
          { state },
        ),
      ]),
    );
  }
  h.at(5_000).issue.feed(
    issueAnswer([issueRow("p", [], { issuesError: "rate" })]),
  );
  h.at(6_000).issue.feed(issueAnswer([issueRow("p", null)]));
  h.at(11_000).issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(1, "CLOSED", {
          createdAt: "2026-12-15T09:00:00Z",
          closedAt: "2026-12-15T11:00:00Z",
          updatedAt: "2026-12-15T11:00:00Z",
        }),
      ]),
    ]),
  );
  check(
    "i7-transitorios",
    h.notifs.length === 1 && h.notifs[0] === "p · issue #1 · cerró",
    h.notifs.join(" | ") || "sin avisos",
  );

  const g = issueHarness(1_000);
  g.issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(1, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T10:00:00Z",
        }),
        issueNode(2, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T10:00:00Z",
        }),
      ]),
    ]),
  );
  g.at(11_000).issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(1, "CLOSED", {
          updatedAt: "2026-12-15T11:00:00Z",
        }),
        issueNode(2, "OPEN", {
          updatedAt: "2026-12-15T11:00:00Z",
        }),
      ]),
    ]),
  );
  g.at(12_000).issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(1, "CLOSED", {
          updatedAt: "2026-12-15T12:00:00Z",
        }),
        issueNode(2, "CLOSED", {
          updatedAt: "2026-12-15T12:00:00Z",
        }),
      ]),
    ]),
  );
  g.at(13_000).issue.feed(issueAnswer([], true));
  g.at(14_000).issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(1, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T14:00:00Z",
        }),
        issueNode(2, "CLOSED", {
          createdAt: "2026-12-15T09:00:00Z",
          closedAt: "2026-12-15T14:00:00Z",
          updatedAt: "2026-12-15T14:00:00Z",
        }),
      ]),
    ]),
  );
  g.at(25_000).issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(1, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T25:00:00Z",
        }),
        issueNode(2, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T25:00:00Z",
        }),
      ]),
    ]),
  );
  check(
    "i7-gate-pendiente",
    g.notifs.length === 2 &&
      g.notifs[0] === "p · issue #1 · cerró" &&
      g.notifs[1] === "p · issue #2 · reabrió",
    g.notifs.join(" | ") || "sin avisos",
  );
}

// (i8) Un proyecto nuevo se siembra sin avisar; uno que desaparece de
// data.projects se olvida y al volver se siembra de nuevo.
{
  const h = issueHarness(1_000);
  h.issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(1, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T10:00:00Z",
        }),
      ]),
    ]),
  );
  h.at(11_000).issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(1, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T10:00:00Z",
        }),
      ]),
      issueRow("q", [
        issueNode(2, "CLOSED", {
          createdAt: "2026-12-15T09:00:00Z",
          closedAt: "2026-12-15T11:00:00Z",
          updatedAt: "2026-12-15T11:00:00Z",
        }),
      ]),
    ]),
  );
  check("i8-nuevo", h.notifs.length === 0, h.notifs.join(" | ") || "sin avisos");

  const qRow = issueRow("q", [
    issueNode(2, "CLOSED", {
      createdAt: "2026-12-15T09:00:00Z",
      closedAt: "2026-12-15T11:00:00Z",
      updatedAt: "2026-12-15T11:00:00Z",
    }),
  ]);
  h.at(12_000).issue.feed(issueAnswer([qRow]));
  h.at(13_000).issue.feed(
    issueAnswer([
      qRow,
      issueRow("p", [
        issueNode(1, "CLOSED", {
          createdAt: "2026-12-15T09:00:00Z",
          closedAt: "2026-12-15T13:00:00Z",
          updatedAt: "2026-12-15T13:00:00Z",
        }),
      ]),
    ]),
  );
  const recienSembrado = h.notifs.length === 0;
  h.at(24_000).issue.feed(
    issueAnswer([
      qRow,
      issueRow("p", [
        issueNode(1, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T24:00:00Z",
        }),
      ]),
    ]),
  );
  check(
    "i8-olvidado",
    recienSembrado &&
      h.notifs.length === 1 &&
      h.notifs[0] === "p · issue #1 · reabrió",
    h.notifs.join(" | ") || "sin avisos",
  );
}

// (i9) Cooldown compartido con la bandeja: un evento de issue dentro de los
// 10 s queda pendiente y sale en el feed siguiente cuando el cooldown vence.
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
  const issue = createIssueAvisos({
    now: () => clock,
    notify,
    getEnabled: () => true,
    projectName: (id) => id,
    cooldown,
  });
  inbox.update([row("s1")]);
  clock = 1_500;
  issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(1, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T10:00:00Z",
        }),
      ]),
    ]),
  );
  clock = 2_000;
  issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(2, "OPEN", {
          createdAt: "2026-12-15T11:00:00Z",
          updatedAt: "2026-12-15T11:00:00Z",
        }),
      ]),
    ]),
  );
  check(
    "i9-cooldown-compartido",
    notifs.length === 1,
    notifs.join(" | ") || "sin avisos",
  );
  clock = 12_000;
  issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(2, "OPEN", {
          createdAt: "2026-12-15T11:00:00Z",
          updatedAt: "2026-12-15T11:00:00Z",
        }),
      ]),
    ]),
  );
  check(
    "i9-pendiente-siguiente",
    notifs.length === 2 && notifs[1] === "p · issue #2 · nuevo",
    notifs.join(" | ") || "sin avisos",
  );
}

// (i10) Apagado: el evento se consume sin encolarlo y no suena al prender;
// clearPending descarta lo encolado.
{
  const off = issueHarness(1_000);
  off.issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(1, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T10:00:00Z",
        }),
      ]),
    ]),
  );
  off.at(2_000).setEnabled(false);
  off.at(3_000).issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(1, "CLOSED", {
          updatedAt: "2026-12-15T11:00:00Z",
        }),
      ]),
    ]),
  );
  off.at(6_000).setEnabled(true);
  off.at(7_000).issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(1, "CLOSED", {
          updatedAt: "2026-12-15T11:00:00Z",
        }),
      ]),
    ]),
  );
  check("i10-apagado", off.notifs.length === 0, off.notifs.join(" | ") || "sin avisos");

  const h = issueHarness(1_000);
  h.issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(1, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T10:00:00Z",
        }),
      ]),
    ]),
  );
  h.at(11_000).issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(1, "CLOSED", {
          updatedAt: "2026-12-15T11:00:00Z",
        }),
      ]),
    ]),
  );
  h.at(12_000).issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(1, "OPEN", {
          updatedAt: "2026-12-15T12:00:00Z",
        }),
      ]),
    ]),
  );
  h.issue.clearPending();
  h.at(22_000).issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(1, "OPEN", {
          updatedAt: "2026-12-15T12:00:00Z",
        }),
      ]),
    ]),
  );
  check(
    "i10-clearPending",
    h.notifs.length === 1 && h.notifs[0] === "p · issue #1 · cerró",
    h.notifs.join(" | ") || "sin avisos",
  );
}

// (i11) Un texto de más de 120 se corta con `…` y no queda nada pendiente.
{
  const long = "p".repeat(100);
  const h = issueHarness(1_000);
  h.issue.feed(
    issueAnswer([
      issueRow(long, [
        issueNode(12345, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T10:00:00Z",
        }),
      ]),
    ]),
  );
  h.at(11_000).issue.feed(
    issueAnswer([
      issueRow(long, [
        issueNode(12345, "CLOSED", {
          updatedAt: "2026-12-15T11:00:00Z",
        }),
      ]),
    ]),
  );
  const text = h.notifs[0] || "";
  check(
    "i11-recorte",
    h.notifs.length === 1 && text.length <= 120 && text.endsWith("…"),
    `${text.length} caracteres`,
  );
  h.at(22_000).issue.feed(
    issueAnswer([
      issueRow(long, [
        issueNode(12345, "CLOSED", {
          updatedAt: "2026-12-15T11:00:00Z",
        }),
      ]),
    ]),
  );
  check(
    "i11-nada-pendiente",
    h.notifs.length === 1,
    `${h.notifs.length} aviso(s)`,
  );
}

// (i12) Un baseline sin issues (`max: null`) avisa el primer issue nuevo o
// cerrado con timestamp; sin timestamp no avisa, y al fijar `max` vuelve la
// comparación estricta.
{
  const firstOpen = issueHarness(1_000);
  firstOpen.issue.feed(issueAnswer([issueRow("p", [])]));
  firstOpen.at(11_000).issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(1, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T10:00:00Z",
        }),
      ]),
    ]),
  );
  check(
    "i12-open-sin-piso",
    firstOpen.notifs.length === 1 && firstOpen.notifs[0] === "p · issue #1 · nuevo",
    firstOpen.notifs.join(" | ") || "sin avisos",
  );

  const firstClosed = issueHarness(1_000);
  firstClosed.issue.feed(issueAnswer([issueRow("p", [])]));
  firstClosed.at(11_000).issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(1, "CLOSED", {
          closedAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T10:00:00Z",
        }),
      ]),
    ]),
  );
  check(
    "i12-closed-sin-piso",
    firstClosed.notifs.length === 1 &&
      firstClosed.notifs[0] === "p · issue #1 · cerró",
    firstClosed.notifs.join(" | ") || "sin avisos",
  );

  const undated = issueHarness(1_000);
  undated.issue.feed(issueAnswer([issueRow("p", [])]));
  undated.at(11_000).issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(1, "OPEN", {
          createdAt: null,
          updatedAt: "2026-12-15T10:00:00Z",
        }),
        issueNode(2, "CLOSED", { updatedAt: "2026-12-15T10:00:00Z" }),
      ]),
    ]),
  );
  check(
    "i12-sin-fecha",
    undated.notifs.length === 0,
    undated.notifs.join(" | ") || "sin avisos",
  );

  const strict = issueHarness(1_000);
  strict.issue.feed(issueAnswer([issueRow("p", [])]));
  strict.at(11_000).issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(1, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T10:00:00Z",
        }),
      ]),
    ]),
  );
  strict.at(22_000).issue.feed(
    issueAnswer([
      issueRow("p", [
        issueNode(1, "OPEN", {
          createdAt: "2026-12-15T09:00:00Z",
          updatedAt: "2026-12-15T10:00:00Z",
        }),
        issueNode(3, "OPEN", {
          createdAt: "2026-12-15T09:30:00Z",
          updatedAt: "2026-12-15T10:30:00Z",
        }),
        issueNode(4, "CLOSED", {
          closedAt: "2026-12-15T09:45:00Z",
          updatedAt: "2026-12-15T10:30:00Z",
        }),
      ]),
    ]),
  );
  check(
    "i12-max-fijado",
    strict.notifs.length === 1 &&
      strict.notifs[0] === "p · issue #1 · nuevo",
    strict.notifs.join(" | ") || "sin avisos",
  );
}

if (failures > 0) {
  console.log(`AVISOS FALLÓ: ${failures} caso(s)`);
  process.exit(1);
}
console.log(`AVISOS OK: ${cases} casos`);
process.exit(0);
