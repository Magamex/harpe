# 0004 — Harpe detector crate

Date: 2026-11-25
Status: accepted
Updated: 2026-11-28 — see `0043` for the held-out capture that closes the
in-sample limitation noted below.

## Context

Harpe needs per-pane agent state for the phase 1 MVP. The phase 0 prototype
(`spike-detector`) showed that OpenCode V1/V2 plugin events cover the main
transitions, while text and screen heuristics cover agents without hooks. Its
accuracy figure was in-sample: the rules were derived from the same frames used
to validate them, so no independent accuracy claim is made here. This crate
ports the behavior into the workspace on top of `harpe-emulator` and
`harpe-pty`; probe-only binaries from the spike are intentionally absent.

## Decisions

### Signal precedence

- Plugin events have priority over heuristics. Once a plugin reports a state,
  screen rules stop changing it. Process death is the exception: `mark_closed`
  overrides any previous plugin state because a forced kill emits no final
  event (base document, section 13.4).
- `EVENT_MAP` keeps V1 names, V2 names and an `observed` flag in one table.
  Raw `session.status` payloads are normalized to `session.status[busy|idle|
  retry]`; non-zero tool exits map to `Error`; `permission.asked` maps to
  `WaitingPermission`.
- Every state change produces a `Transition` with timestamp, source and rule
  id, so the UI and reports can explain why a pane changed.

### Declarative heuristics

- Rules live in `config/heuristics.json` and are embedded with `include_str!`
  as the default. `HeuristicsConfig::load` allows replacing them without a
  rebuild, including at runtime through `Detector::set_config`.
- A rule combines text predicates (`any`, `all`, `none`, `non_empty`, case
  folding) with screen predicates (`alt_screen`, `cursor_visible`). The highest
  matching priority wins. Each rule records its provenance (`source`) so a
  future capture can disprove it.
- Rules only read `harpe_emulator::ScreenSnapshot`; no detector module imports
  `alacritty_terminal`. The spinner, build banner, TUI idle prompt and CLI
  cursor rules come from the phase 0 recordings and are not treated as
  independent validation.

### Session filter for V2

- OpenCode V2's `ctx.event.subscribe()` delivers events from every session in
  the server. `Detector::with_session_filter` drops signals whose
  `sessionID`/`session_id` does not match the pane. Events with no session id
  are still accepted, preserving V1 behavior.
- The runner exposes the same filter as `--session <id>`, so a mixed recording
  can be scored against one pane.

### Recording runner and CLI

- `harpe-pty::recording::read_jsonl` reads canonical recordings;
  `b64_decode` decodes PTY payloads. Recordings with diagnostic lines
  (`ground_truth`, `plugin_event` or raw plugin logs) fall back to a permissive
  line reader that reports bad lines as warnings instead of failing the run.
- `score` pairs labels with transitions by destination state and a configurable
  time window (`--tolerance-ms`, default 5000). `print_report` is the only CLI
  output format; no telemetry is emitted.
- The binary is `harpe-detector`, with `run <recording>` and options
  `--config`, `--session` and `--tolerance-ms`.

## Licenses

- `harpe-detector`, `harpe-emulator`, `harpe-pty`: MIT OR Apache-2.0
  (workspace package license).
- `anyhow`, `serde`, `serde_json`, `clap` 1.x/4.x: MIT OR Apache-2.0
  (workspace dependencies).
- Transitive through `harpe-emulator`: `alacritty_terminal` 0.26.0,
  Apache-2.0. Transitive through `harpe-pty`: `portable-pty` 0.9.0, MIT;
  `base64` 0.22, MIT OR Apache-2.0.

No GPL/AGPL dependency is introduced. Every dependency license is also noted
inline in `crates/harpe-detector/Cargo.toml`.

## Consequences

- Detection is deterministic and inspectable; a heuristic can be disabled by
  editing JSON, and a plugin integration can supersede it without touching the
  detector.
- The in-sample limitation described above was addressed by the held-out
  capture in `0043`: a fresh OpenCode V2 session with aligned PTY frames and
  plugin events, covering permission denials, errors, retries and forced
  shutdown, scored at 100% (19/19). The screen heuristics themselves were not
  re-derived from that capture, so their provenance limitation survives; what
  `0043` closes is the independent capture and the state coverage.
- The runner is a diagnostic tool for recordings, not a production state
  watcher; the daemon supplies live bytes and events to `Detector` directly.

## Verification (Windows, 2026-11-25)

- Pre-existing `cargo build --workspace`: success with the two pre-existing
  manifest warnings (`authors`, `repository`).
- `cargo test -p harpe-detector`: 21 passed, 0 failed (library); binary and doc
  tests contain no cases.
- `cargo clippy -p harpe-detector --all-targets -- -D warnings`: clean; only
  the two pre-existing workspace manifest warnings remain.
- `cargo build --workspace`: success with the same two manifest warnings.
- CLI smoke test with a synthetic mixed recording and `--session s1
  --tolerance-ms 1000`: heuristic `Working`, plugin `Done`, `Closed` on process
  exit, 100% (2/2) against its two labels. This is a wiring check, not an
  accuracy measurement.
