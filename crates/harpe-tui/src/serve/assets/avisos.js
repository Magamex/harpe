"use strict";

// One queue of notices, reused by the inbox and by the projects' pull
// requests: which edges were already seen, the shared cooldown, the pruning of
// what left and the revalidation against the current rows. The page keeps the
// DOM, the browser permission and the switch; this file stays free of them so
// Node can test the same behaviour without a browser.
(function () {
  const COOLDOWN_MS = 10_000;
  const MAX_TEXT = 120;

  /// The inbox flavour: one row of the inbox, keyed by id and reasons, so a
  /// row that changes its condition is a different edge.
  function rowKey(row) {
    return `${row.id}|${(row.reasons || []).join(",")}`;
  }

  /// `now()` reads the clock, `notify(text)` shows a notice and reports whether
  /// it worked, `getEnabled()` says whether a notice may be shown at all
  /// (switch, API and permission). `keyOf(row)` builds the edge key, `textOf`
  /// its notice text, `edgeOf` decides whether a row is a new edge, `setTitle`
  /// (optional) paints a count and `cooldown` is a shared `{ at }` so two
  /// instances never sound within the same 10 s.
  function createAvisos({
    now,
    notify,
    setTitle,
    getEnabled,
    keyOf,
    textOf,
    edgeOf,
    cooldown,
  }) {
    const seen = new Set();
    const pending = new Map();
    const shared = cooldown || { at: Number.NEGATIVE_INFINITY };
    const isEdge = edgeOf || ((row) => row.age_ms === null || row.age_ms === undefined);

    function prune(rows) {
      const keys = new Set(rows.map(keyOf));
      for (const key of seen) {
        if (!keys.has(key)) seen.delete(key);
      }
      for (const key of [...pending.keys()]) {
        if (!keys.has(key)) pending.delete(key);
      }
      return keys;
    }

    function flush(rows) {
      if (!pending.size) return;
      // A permission that is not granted keeps the queue: it may come back.
      if (!getEnabled()) return;
      const at = now();
      if (at - shared.at < COOLDOWN_MS) return;
      const present = new Map(rows.map((row) => [keyOf(row), row]));
      const texts = [];
      for (const key of [...pending.keys()]) {
        pending.delete(key);
        // A row that was acked or changed its condition no longer warns.
        const row = present.get(key);
        if (!row) continue;
        const text = String(textOf(row) || "").slice(0, MAX_TEXT);
        if (text && !texts.includes(text)) texts.push(text);
      }
      if (!texts.length) return;
      let sent = false;
      for (const text of texts) {
        let ok = false;
        try {
          ok = notify(text) !== false;
        } catch (_) {
          ok = false;
        }
        sent = sent || ok;
      }
      if (sent) shared.at = at;
    }

    /// One poll: paints the count, keeps the memory bounded to what is on
    /// screen and announces the edges the cooldown allows.
    function update(rows) {
      if (setTitle) setTitle(rows.length);
      prune(rows);
      rows.forEach((row) => {
        const key = keyOf(row);
        if (seen.has(key)) return;
        seen.add(key);
        if (!isEdge(row) || !getEnabled()) return;
        pending.set(key, row);
      });
      flush(rows);
    }

    /// Seeds the memory without queueing or announcing: the first load and a
    /// gate that just opened must not read as a change.
    function prime(rows) {
      if (setTitle) setTitle(rows.length);
      prune(rows);
      rows.forEach((row) => seen.add(keyOf(row)));
    }

    /// Turning the switch off wins over anything already queued.
    function clearPending() {
      pending.clear();
    }

    return { update, prime, clearPending };
  }

  /// States that say nothing about the PR: they neither feed the queue nor
  /// overwrite the signature already known for the project.
  const PR_UNAVAILABLE = new Set([
    "deadline",
    "rate",
    "sin gh",
    "sin sesión",
    "sin permiso",
    "error",
  ]);

  /// One project's PR, flattened: the signature that decides whether there is
  /// something new to say. The counts go with the state because `checks ok`
  /// does not change when the checks go from three to five.
  function prSignature(row) {
    const pull = row.pull || null;
    const checks = (pull && pull.checks) || null;
    return {
      id: row.id,
      state: row.state,
      number: pull ? pull.number : 0,
      draft: pull ? Boolean(pull.draft) : false,
      review: pull ? pull.review : "",
      checks: checks ? checks.state : "none",
      ok: checks ? checks.ok : 0,
      fail: checks ? checks.fail : 0,
      pending: checks ? checks.pending : 0,
      skip: checks ? checks.skip : 0,
      total: checks ? checks.total : 0,
      truncated: checks ? Boolean(checks.truncated) : false,
    };
  }

  /// The one-line notice of a PR change: the project, the PR and what moved.
  function prNotice(signature, projectName) {
    if (signature.state !== "ok") return "";
    const name = projectName(signature.id);
    if (!signature.number) return `${name} · sin PR`;
    const states = {
      ok: "ok",
      fail: "fallan",
      pending: "pendientes",
      skip: "salteados",
    };
    const checks =
      signature.checks === "none"
        ? "sin checks"
        : `checks ${states[signature.checks] || signature.checks}`;
    const motive =
      signature.review === "cambios pedidos" ? "cambios pedidos" : checks;
    return `${name} · PR #${signature.number} · ${motive}`;
  }

  /// The PR queue: one signature per project, fed with each `/api/github`
  /// answer. `feed` keeps the last known signature across transient errors and
  /// primes on the first answer (and on the first after the gate opens).
  function createPrAvisos({ now, notify, getEnabled, projectName, cooldown }) {
    const queue = createAvisos({
      now,
      notify,
      getEnabled,
      keyOf: (signature) => JSON.stringify(signature),
      textOf: (signature) => prNotice(signature, projectName),
      edgeOf: () => true,
      cooldown,
    });
    const last = new Map();
    let primed = false;
    return {
      feed(data) {
        if (data.gated === true) {
          // The next enabled answer is a new baseline, not a change.
          primed = false;
          return;
        }
        const rows = data.projects || [];
        const ids = new Set(rows.map((row) => row.id));
        for (const id of [...last.keys()]) {
          if (!ids.has(id)) last.delete(id);
        }
        const signatures = [];
        rows.forEach((row) => {
          if (PR_UNAVAILABLE.has(row.state)) {
            const known = last.get(row.id);
            if (known) signatures.push(known);
            return;
          }
          const signature = prSignature(row);
          last.set(row.id, signature);
          signatures.push(signature);
        });
        if (!primed) {
          queue.prime(signatures);
          primed = true;
          return;
        }
        queue.update(signatures);
      },
      clearPending() {
        queue.clearPending();
      },
    };
  }

  const api = {
    COOLDOWN_MS,
    createAvisos,
    createPrAvisos,
    prNotice,
    prSignature,
    rowKey,
  };
  if (typeof window !== "undefined") window.HarpeAvisos = api;
  if (typeof module === "object" && module.exports) module.exports = api;
})();
