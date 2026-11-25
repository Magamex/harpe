# 0003 — Harpe server crate

Date: 2026-11-25
Status: accepted

## Context

Harpe needs a daemon that owns the PTYs so clients can disconnect and reconnect
without killing an agent. Phase 0 verified this on Windows with a disposable
prototype: named-pipe transport, sub-second reconnect, PTYs surviving client
death and a hard scrollback cap. This crate ports that behaviour into the real
workspace on top of `harpe-pty` and `harpe-emulator`; the spike's probe-only
commands (`bench_memory`, `session.inject`, `probe_kill`, `probe_events`) are
deliberately absent from the product.

## Decisions

### Transport and protocol

- JSON messages delimited by `\n` over a Windows named pipe,
  `\\.\pipe\harpe` by default, with at most 64 pipe instances. Named pipes are
  local-only by default, work with ConPTY-era Windows without a TCP listener,
  and need no authentication for the local user's daemon.
- On macOS/Linux the same protocol uses a Unix socket derived from the pipe name
  in the temp directory. `daemon::run` and `Client` share one generic stream
  handler, so only the accept/connect side is platform-specific.
- A request carries `method` plus `params`; a streaming event carries `event`.
  Base64 encodes all PTY bytes so escape sequences and CRLF survive JSON.
- `session.attach` replies with `ok`, then sends one `output` event with the
  scrollback snapshot at offset `0`. Live chunks are accepted only at or after
  `next_offset`, so a reconnect never duplicates or loses bytes.
- Streaming accepts `input`, `resize`, `detach` and `shutdown`. A `detach`
  terminates that connection; a later control request needs a new connection.
  The daemon detaches the subscriber when the connection closes, so dropping a
  client never kills the PTY.

### Session lifetime and memory

- Each session owns one worker thread running `harpe-pty::PtySession` and one
  async forwarder. The worker drains output in bounded windows; the forwarder
  updates scrollback and fans chunks out to independent subscribers. Control
  commands travel through an mpsc channel so no client can block the reader.
- `SCROLLBACK_LIMIT = 10_000` complete lines. Phase 0 measured reconnects under
  one second with this cap and a 10 MB payload, while the hard line limit keeps
  memory per pane bounded — a repeated user complaint about competing tools.
  Trimming happens on whole lines, so a snapshot never ends mid-line.
- `session.close` kills the child and clears subscribers. Removing a session
  from the manager does not kill unrelated sessions; `clear` is used only on
  daemon shutdown.

### Attached viewer

- `harpe-emulator` supplies owned `ScreenSnapshot` values. A small private
  crossterm 0.28 backend draws snapshots into ratatui 0.30: ratatui 0.30 pulls
  its own crossterm 0.29, while Harpe's event API is pinned to the workspace's
  crossterm 0.28, so sharing types across versions is avoided.
- Redraws are gated by `ScreenSnapshot::version` and an FPS cap. Input
  translation covers keys (including application cursor mode), paste with
  bracketed-paste markers, SGR/X10 mouse, focus events and resize.
- `Ctrl+Shift+Q` detaches without killing the session; `Shift+PgUp`/`PgDn`
  browse history outside alternate screen. A drop guard plus a panic hook
  always restore raw mode, mouse capture, the alternate screen and the cursor.
- The CLI binary is `harped`, with `serve`, `list`, `new`, `attach`, `stats` and
  `shutdown`; every subcommand accepts `--pipe`.

### Security and deferred work

- No telemetry, login or account. The pipe is local-only; authentication,
  tokens and per-client permissions remain future work (phase 2 API design).
- Sessions are not restored across a daemon restart in this iteration.

## Licenses

- `harpe-server`, `harpe-emulator`, `harpe-pty`: MIT OR Apache-2.0
  (workspace package license).
- `tokio` 1.x: MIT.
- `serde`, `serde_json`, `anyhow`: MIT OR Apache-2.0.
- `uuid` 1.x: Apache-2.0 OR MIT.
- `clap` 4.x: MIT OR Apache-2.0.
- `ratatui` 0.30 and transitive `ratatui-core`/`ratatui-crossterm`: MIT.
- `crossterm` 0.28: MIT.
- `base64` 0.22.1: MIT OR Apache-2.0 (checked on crates.io, 2026-11-25).

No GPL/AGPL dependency is introduced.

## Consequences

- Tests use `\\.\pipe\harpe-test-<uuid>` so they can run in parallel; each
  daemon is shut down gracefully at the end of a test.
- `session.list` reports `alive` from the PTY worker, not from client presence.
- The viewer keeps its own emulator; the daemon never renders.

## Verification (Windows, 2026-11-25)

- Pre-existing `cargo build --workspace`: success, with manifest warnings about
  unused workspace dependencies before this crate consumed them.
- `cargo test -p harpe-server --test server -- --test-threads=1`: 5 passed,
  0 failed in 1.45 s (ping, lifecycle, reconnect, client drop, scrollback cap).
- `cargo test -p harpe-server`: 10 unit tests plus the 5 integration tests
  passed; no doc tests.
- `cargo clippy -p harpe-server --all-targets -- -D warnings`: clean. Cargo
  still prints two pre-existing workspace manifest warnings (`authors`,
  `repository`).
- `cargo build --workspace`: success with only those two manifest warnings.
