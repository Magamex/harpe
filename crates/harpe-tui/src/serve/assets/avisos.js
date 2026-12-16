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
  /// its notice text (`rows` is the whole batch being announced), `edgeOf`
  /// decides whether a row is a new edge, `setTitle` (optional) paints a count
  /// and `cooldown` is a shared `{ at }` so two instances never sound within
  /// the same 10 s.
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
    }

    function flush(rows) {
      if (!pending.size) return;
      // A permission that is not granted keeps the queue: it may come back.
      if (!getEnabled()) return;
      const at = now();
      if (at - shared.at < COOLDOWN_MS) return;
      const present = new Map(rows.map((row) => [keyOf(row), row]));
      const batch = [];
      for (const key of [...pending.keys()]) {
        pending.delete(key);
        // A row that was acked or changed its condition no longer warns.
        const row = present.get(key);
        if (row) batch.push(row);
      }
      if (!batch.length) return;
      const lines = [];
      for (const row of batch) {
        const text = String(textOf(row, batch) || "").trim();
        if (text && !lines.includes(text)) lines.push(text);
      }
      if (!lines.length) return;
      // One notice per flush, whatever the size of the batch; a text over the
      // cap is cut, not postponed: the limit is the notice, not the queue.
      let text = lines.join("\n");
      if (text.length > MAX_TEXT) text = `${text.slice(0, MAX_TEXT - 1)}…`;
      let sent = false;
      try {
        sent = notify(text) !== false;
      } catch (_) {
        sent = false;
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

    /// Seeds the memory without queueing or announcing: the first load, a gate
    /// that just opened, or a project's first non-transient state.
    function prime(rows) {
      if (setTitle) setTitle(rows.length);
      rows.forEach((row) => seen.add(keyOf(row)));
    }

    /// Turning the switch off wins over anything already queued.
    function clearPending() {
      pending.clear();
    }

    return { update, prime, clearPending };
  }

  /// States that say nothing certain about the PR: a transient failure or a
  /// project that stopped being a GitHub repo. They neither feed the queue nor
  /// prune the signature already known for the project.
  const PR_UNAVAILABLE = new Set([
    "deadline",
    "rate",
    "sin gh",
    "sin sesión",
    "sin permiso",
    "error",
    "sin repo",
    "sin remoto",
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

  /// The one-line notice of a PR change: the project, the PR, its checks and
  /// the review, so a change of review reads as one.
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
    const review = signature.review || "sin revisión";
    return `${name} · PR #${signature.number} · ${checks} · ${review}`;
  }

  /// The PR queue: one signature per project, fed with each `/api/github`
  /// answer. `feed` keeps the last known signature across transient errors,
  /// treats a project's first non-transient state as its baseline and primes
  /// on the first answer (and on the first after the gate opens).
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
        const baselines = [];
        rows.forEach((row) => {
          if (PR_UNAVAILABLE.has(row.state)) {
            const known = last.get(row.id);
            if (known) signatures.push(known);
            return;
          }
          const signature = prSignature(row);
          if (!last.has(row.id)) baselines.push(signature);
          last.set(row.id, signature);
          signatures.push(signature);
        });
        if (!primed) {
          queue.prime(signatures);
          primed = true;
          return;
        }
        // A project seen for the first time is seeded, never announced.
        if (baselines.length) queue.prime(baselines);
        queue.update(signatures);
      },
      clearPending() {
        queue.clearPending();
      },
    };
  }

  /// The issue notices: one per project, fed with each `/api/github` answer.
  /// The recent window is a small delta (new / closed / reopened) against the
  /// last good snapshot; transients keep the baseline and never announce.
  function createIssueAvisos({ now, notify, getEnabled, projectName, cooldown }) {
    const shared = cooldown || { at: Number.NEGATIVE_INFINITY };
    const last = new Map();
    const pending = new Map();
    let primed = false;

    const KNOWN_LIMIT = 200;
    const VERBS = { nuevo: "nuevo", cerro: "cerró", reabrio: "reabrió" };

    function windowNodes(row) {
      if (!Array.isArray(row.issues_recent)) return null;
      return row.issues_recent.filter(
        (node) =>
          node &&
          typeof node === "object" &&
          (node.state === "OPEN" || node.state === "CLOSED") &&
          typeof node.number === "number",
      );
    }

    function windowMax(nodes) {
      let max = null;
      for (const node of nodes) {
        if (
          typeof node.updatedAt === "string" &&
          (max === null || node.updatedAt > max)
        ) {
          max = node.updatedAt;
        }
      }
      return max;
    }

    function touch(known, number, state) {
      known.delete(number);
      known.set(number, state);
      while (known.size > KNOWN_LIMIT) {
        known.delete(known.keys().next().value);
      }
    }

    function baseline(nodes) {
      const known = new Map();
      for (const node of nodes) touch(known, node.number, node.state);
      return { max: windowMax(nodes), known };
    }

    /// A timestamp proves an unknown node's edge when there is no initial
    /// floor (`max === null`, e.g. a project whose baseline had no issues) or
    /// when it is strictly newer than the last good window's max.
    function reached(timestamp, max) {
      if (typeof timestamp !== "string") return false;
      if (max === null) return true;
      return timestamp > max;
    }

    function eventsFor(state, nodes) {
      const events = [];
      const open = nodes.filter((node) => node.state === "OPEN");
      const closed = nodes.filter((node) => node.state === "CLOSED");
      for (const node of open) {
        const prev = state.known.get(node.number);
        if (prev === "CLOSED") events.push([node.number, VERBS.reabrio]);
        else if (prev === undefined && reached(node.createdAt, state.max)) {
          events.push([node.number, VERBS.nuevo]);
        }
      }
      for (const node of closed) {
        const prev = state.known.get(node.number);
        if (prev === "OPEN") events.push([node.number, VERBS.cerro]);
        else if (prev === undefined && reached(node.closedAt, state.max)) {
          events.push([node.number, VERBS.cerro]);
        }
      }
      return events;
    }

    function advance(state, nodes) {
      for (const node of nodes) touch(state.known, node.number, node.state);
      const max = windowMax(nodes);
      if (max !== null) state.max = max;
    }

    function record(projectId, number, verb) {
      return { projectId, text: `${projectName(projectId)} · issue #${number} · ${verb}` };
    }

    function flush() {
      if (!pending.size) return;
      if (!getEnabled()) return;
      const at = now();
      if (at - shared.at < COOLDOWN_MS) return;
      const lines = [];
      for (const item of pending.values()) {
        if (item.text && !lines.includes(item.text)) lines.push(item.text);
      }
      if (!lines.length) return;
      let text = lines.join("\n");
      if (text.length > MAX_TEXT) text = `${text.slice(0, MAX_TEXT - 1)}…`;
      let sent = false;
      try {
        sent = notify(text) !== false;
      } catch (_) {
        sent = false;
      }
      if (sent) {
        shared.at = at;
        pending.clear();
      }
    }

    return {
      feed(data) {
        if (!data) return;
        if (data.gated === true) {
          primed = false;
          last.clear();
          pending.clear();
          return;
        }
        if (!Array.isArray(data.projects)) return;
        const rows = data.projects.filter(
          (row) => row && typeof row.id === "string",
        );
        const ids = new Set(rows.map((row) => row.id));
        for (const id of [...last.keys()]) {
          if (!ids.has(id)) last.delete(id);
        }
        for (const [key, item] of [...pending.entries()]) {
          if (!ids.has(item.projectId)) pending.delete(key);
        }
        if (!primed) {
          for (const row of rows) {
            if (row.state !== "ok" || row.issues_error != null) continue;
            const nodes = windowNodes(row);
            if (!nodes) continue;
            last.set(row.id, baseline(nodes));
          }
          primed = true;
          return;
        }
        const fresh = [];
        for (const row of rows) {
          if (row.state !== "ok" || row.issues_error != null) continue;
          const nodes = windowNodes(row);
          if (!nodes) continue;
          const state = last.get(row.id);
          if (!state) {
            last.set(row.id, baseline(nodes));
            continue;
          }
          const events = eventsFor(state, nodes);
          advance(state, nodes);
          for (const [number, verb] of events) {
            fresh.push(record(row.id, number, verb));
          }
        }
        if (getEnabled() && fresh.length) {
          for (const item of fresh) {
            const key = `${item.projectId}|${item.text}`;
            if (!pending.has(key)) pending.set(key, item);
          }
        }
        flush();
      },
      clearPending() {
        pending.clear();
      },
    };
  }

  const api = {
    COOLDOWN_MS,
    createAvisos,
    createIssueAvisos,
    createPrAvisos,
    prNotice,
    prSignature,
    rowKey,
  };
  if (typeof window !== "undefined") window.HarpeAvisos = api;
  if (typeof module === "object" && module.exports) module.exports = api;
})();
