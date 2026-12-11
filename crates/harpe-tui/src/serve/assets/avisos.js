"use strict";

// The inbox notice queue of /home: which block edges were already seen, the
// 10 s cooldown, the pruning of what left the inbox and the revalidation
// against the rows still on screen. The page keeps the DOM, the browser
// permission and the switch; this file stays free of them so Node can test the
// same behaviour without a browser.
(function () {
  const COOLDOWN_MS = 10_000;

  /// One row of the inbox, keyed by id and reasons: a row that changes its
  /// condition is a different edge.
  function rowKey(row) {
    return `${row.id}|${(row.reasons || []).join(",")}`;
  }

  /// `now()` reads the clock, `notify(text)` shows a notice and reports whether
  /// it worked, `setTitle(n)` paints the pending count and `getEnabled()` says
  /// whether a notice may be shown at all (switch, API and permission).
  function createAvisos({ now, notify, setTitle, getEnabled }) {
    const seen = new Set();
    const pending = new Map();
    // Far in the past: the first edge never waits for the cooldown, and a fake
    // clock starting at zero sees what the page sees.
    let announcedAt = Number.NEGATIVE_INFINITY;

    function flush(rows) {
      if (!pending.size) return;
      // A permission that is not granted keeps the queue: it may come back.
      if (!getEnabled()) return;
      const at = now();
      if (at - announcedAt < COOLDOWN_MS) return;
      const present = new Set(rows.map(rowKey));
      const reasons = [];
      for (const [key, why] of [...pending]) {
        pending.delete(key);
        // A row that was acked or changed its condition no longer warns.
        if (!present.has(key)) continue;
        reasons.push(...why);
      }
      if (!reasons.length) return;
      const text = `bandeja · ${[...new Set(reasons)].join(", ") || "pendiente"}`.slice(
        0,
        120,
      );
      let sent = false;
      try {
        sent = notify(text) !== false;
      } catch (_) {
        sent = false;
      }
      if (sent) announcedAt = at;
    }

    /// One poll of the inbox: paints the count, keeps the memory bounded to
    /// what is on screen and announces the edges the cooldown allows.
    function update(rows) {
      setTitle(rows.length);
      const keys = new Set(rows.map(rowKey));
      for (const key of seen) {
        if (!keys.has(key)) seen.delete(key);
      }
      for (const key of [...pending.keys()]) {
        if (!keys.has(key)) pending.delete(key);
      }
      rows.forEach((row) => {
        const key = rowKey(row);
        if (seen.has(key)) return;
        seen.add(key);
        const edge = row.age_ms === null || row.age_ms === undefined;
        if (!edge || !getEnabled()) return;
        pending.set(key, row.reasons || []);
      });
      flush(rows);
    }

    /// Turning the switch off wins over anything already queued.
    function clearPending() {
      pending.clear();
    }

    return { update, clearPending };
  }

  const api = { COOLDOWN_MS, createAvisos, rowKey };
  if (typeof window !== "undefined") window.HarpeAvisos = api;
  if (typeof module === "object" && module.exports) module.exports = api;
})();
