# 0009 — Agent sidebar before panes and layouts

Date: 2026-11-26
Status: accepted

## Context

The MVP needs an agent-aware view, not just a tmux-like key prefix. The base
document asks for agent states, a notification when an agent gets blocked and a
bounded resource panel (sections 7 and 9), while a native OS window is listed
only as an optional phase 4. The repo's standing decision is `ratatui +
crossterm`, so the first slice is a full-screen TUI that looks like an agent
list, not a bare shell.

`tmux-style` remains a **control model** (reserved prefix keys so the child TUI
keeps every other keystroke), not the visual target. Panels, tabs and layouts
are the next slice underneath this sidebar.

## Decision

1. **Detection lives in the daemon.** Each `Session` owns a
   `harpe_detector::Detector` fed with the same PTY chunks as the scrollback and
   resized with the PTY. `session.list` exposes `state` (`AgentState::as_str()`),
   `needs_decision`, `lines`, `bytes` and `limit_lines`. This gives every client
   one source of truth, independent of who is attached. Plugin events are not
   wired into the daemon yet; heuristics and process exit are.
2. **One state vocabulary.** The sidebar uses the detector's `AgentState`
   directly. The four workflow states of section 5.3 belong to the phase 2 flow
   and are not introduced here. `needs_decision` is true only for
   `WaitingPermission`; `Error` is visible but does not page the operator.
3. **Notifications are edge triggered.** `AgentDashboard` remembers which
   session ids were blocked and emits a notice only on entry. The notice strip
   is capped at eight entries and shows the newest three. Polling an already
   blocked agent does not repeat the alert.
4. **Resources start honest and small.** The panel shows scrollback usage and
   its line cap, which is measured today. Per-panel CPU, RSS and child-process
   accounting (section 7) is deferred rather than faked.
5. **Interaction.** `harpe agents` polls `session.list` every 250 ms
   (configurable with `--interval-ms`). Up/Down or j/k select, mouse click on
   the sidebar selects, Enter detaches the dashboard and calls `attach_view`
   for the selected session, q/Esc quits. The terminal is restored before
   attaching so only one screen owns raw mode.

## Tests

- `harpe-server::session::tests::detector_follows_output_and_marks_closed`:
  PTY chunks drive `Unknown -> Working -> WaitingPermission -> Closed`.
- `harpe-tui/tests/agents_dashboard.rs`: state/resource mapping, edge-triggered
  notices, bounded selection across updates, byte formatting and a
  `TestBackend` render containing the sidebar, detail and notice panes.

## Verification (Windows, 2026-11-26)

- `cargo test --workspace`: exit 0, 77 passed, 0 failed.
- `cargo clippy --workspace --all-targets -- -D warnings`: exit 0; only the two
  pre-existing workspace manifest warnings remain.
- `cargo build --release`: exit 0.
- Smoke test against a real `harped` on a private named pipe: a live process
  printing `esc interrupt` reports `state: Working` through `harpe server
  list`; after exit, `state: Closed`.
