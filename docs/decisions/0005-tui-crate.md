# 0005 — Harpe TUI crate

Date: 2026-11-25
Status: accepted

## Context

`harpe-tui` is the presentation layer ported from the phase 0 viewer
(`spike/src/view/{input,render,mod}.rs`). The spike used
`spike::view::emulator::*`; the workspace crate uses `harpe_emulator::*`
exclusively, so no TUI module imports `alacritty_terminal`. It owns input
translation, snapshot rendering, the terminal-independent viewer session, the
interactive loop, offline replay and the `harpe` CLI.

A pre-change `cargo build --workspace` was run first: success, with only the two
pre-existing manifest warnings (`authors`, `repository`).

## Decisions

### Dedicated crossterm 0.28 backend

`render::Crossterm28Backend<W>` implements `ratatui::backend::Backend` against
crossterm 0.28, the same version used for `crossterm::event`. Ratatui 0.30 ships
its own crossterm backend, but its default crossterm feature tracks a different
major-minor version (0.29 in this lockfile). Using our own small backend keeps
input and output on one event/style API and avoids mixed protocol behavior.
Only the methods ratatui needs for diff-based drawing are implemented:
`draw`, cursor handling, clear, size/window size and flush. Scrolling-region
methods are not enabled in the workspace ratatui features.

Colors cross the emulator boundary as `Paint` and are mapped to ratatui colors
by `paint_to_ratatui`. `paint_frame` writes cells directly into the frame
buffer so the emulator grid never becomes a widget tree.

### Generic viewer session

`ViewSession<B: Backend>` is generic over the backend. `run` supplies
`Crossterm28Backend<Stdout>`; tests and replay supply `TestBackend`. The session
has no terminal I/O: it owns a `PtySession`, an `Emulator`, a `Renderer`, the
last snapshot and `ViewStats`. This keeps spawn/pump/resize/input handling
testable without a real terminal and lets the same code serve the future
binary and the daemon-side viewer.

`Renderer` skips redraws by snapshot `version` and enforces an FPS cap;
`draw_now` keeps the version check but ignores the cap so the final frame is
never stale. Both counters land in `RenderStats`.

### Input translation is pure

Functions in `input` take `Modes` from the caller rather than reading emulator
state. `Ctrl+Shift+Q` is the reserved exit chord; `Esc` is forwarded because
agents use it for cancellation. Key releases, lock keys and unmappable keys are
dropped. Paste/focus/mouse encoding honors 2004, 1004, SGR 1006 and X10 modes.
The spike's four table tests were ported to the workspace types.

### Terminal restoration

`run` enables raw mode and the alternate screen, installs a drop guard and a
one-shot panic hook that restores raw mode, mouse capture, alternate screen and
cursor shape. `ViewOptions` keeps the spike's fields (`max_ms` is available for
bounded runs; the CLI currently leaves it unset). Stats can be written as JSON
with `--stats`, and recordings with `--record`.

### Replay without the spike's replay crate

`run_replay` reads canonical JSONL through
`harpe_pty::recording::read_jsonl`, decodes payloads with `b64_decode` and feeds
the bytes to two `harpe_emulator::Emulator` instances in the same process: one
is rendered through a `TestBackend`, the other supplies reference snapshots.
The report compares rendered text, colors/attributes, cursor and alternate-screen
state between the two, emitting `ReplayDiff` entries. `max_render_events`
controls the sampling stride; a final `draw_now` guarantees a current frame.
This deliberately does not port the spike's `replay` crate or its
`testbackend_coincide_con_replay` test: the comparison is snapshot vs snapshot
inside one engine and validates the presentation path, not a second engine.

### CLI and daemon delegation

The `harpe` binary has `view`, `replay` and `server` subcommands. `server
serve/list/new/attach/stats/shutdown` delegate to `harpe_server::daemon` and
`harpe_server::client`, so no protocol logic is duplicated. `clap` and `tokio`
were added to `harpe-tui/Cargo.toml` (with license comments) because the CLI and
the async server client require them.

### Known dependency-direction limitation

The required dependency direction is `harpe-tui → harpe-server`. Cargo does not
allow the reverse dependency as well, so `harpe-server::client::attach_view`
still uses its own private input/render helpers today; `harpe-tui` cannot be
wired into it as a normal dependency without a cycle. `harpe-tui` is therefore
the presentation layer for the new binary and replay/tests now, and the single
implementation for daemon attach requires a follow-up change: invert the
dependency (for example by moving the CLI into a thin binary crate or the
client API into its own crate) and then delete the duplicate renderer from
`harpe-server::client`. This is a deviation from the "used by harpe-server for
attach_view" goal, stated here rather than claimed as done.

## Licenses

- `harpe-tui`, `harpe-emulator`, `harpe-pty`, `harpe-server`: MIT OR Apache-2.0
  (workspace package license).
- `ratatui` 0.30.2: MIT. Its default crossterm feature pulls `crossterm` 0.29
  through `ratatui-crossterm`; both are MIT. Harpe's own backend uses
  `crossterm` 0.28.1, MIT.
- `anyhow` 1.x, `serde` 1.x, `serde_json` 1.x, `clap` 4.x: MIT OR Apache-2.0
  (workspace dependencies).
- `tokio` 1.x: MIT (workspace dependency).
- Transitive through `harpe-emulator`: `alacritty_terminal` 0.26.0, Apache-2.0.
- Transitive through `harpe-pty`/`harpe-server`: `portable-pty` 0.9.0, MIT;
  `base64` 0.22, MIT OR Apache-2.0.

No GPL/AGPL dependency is introduced. Every direct dependency license is also
noted inline in `crates/harpe-tui/Cargo.toml`.

## Consequences

- Viewer logic is testable without a terminal, and a failed attach cannot
  corrupt the caller's terminal state.
- Rendering is versioned and rate-limited, so idle sessions do no redraw work.
- Replay reports are deterministic and inspectable; they do not claim to
  validate a second emulation engine.
- The duplicated renderer in `harpe-server::client` remains a cleanup item;
  until the dependency is inverted, bug fixes to input/render must be applied
  to both places.

## Verification (Windows, 2026-11-25)

- Pre-change `cargo build --workspace`: success (two pre-existing manifest
  warnings).
- `cargo test -p harpe-tui`: 9 library tests + 5 integration tests passed,
  0 failed.
- `cargo clippy -p harpe-tui --all-targets -- -D warnings`: clean; only the two
  pre-existing workspace manifest warnings remain.
- `cargo build --workspace`: success with the same two manifest warnings.
- CLI smoke check: `harpe --help`, `harpe view --help`, `harpe replay --help`
  and `harpe server --help` list the subcommands and options above.
- CLI replay smoke check with a synthetic three-event, BOM-less JSONL recording:
  `text_equal`, `attrs_equal`, `cursor_equal` and `alt_screen_equal` were all
  `true`, `diffs` was empty and the last frame line was `hola`. Recordings must
  use the canonical lowercase event tags (`start`, `output`, `resize`, `end`);
  a UTF-8 BOM or capitalized tag is rejected by `read_jsonl`.
