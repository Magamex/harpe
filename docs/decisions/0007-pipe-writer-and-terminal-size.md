# 0007 — Serialized pipe writer and terminal-derived session size

Date: 2026-11-25
Status: accepted

## Context

`handle_client` used `protocol::send(reader.get_mut(), ...)` from several places
in the same connection: output chunks, control responses in attached mode, and
the `session.attach` response plus snapshot in pre-attach mode. `protocol::send`
performs `write_all` followed by `flush`, so a frame is only atomic if no other
sender can write to the same stream in between. The failure mode is a client
seeing `trailing characters` when it parses a line that contains parts of two
JSON messages.

The size of a new session also defaulted to a hard-coded 80x24 in both CLIs
that call `client::new`. When the real terminal is larger, OpenCode draws its
TUI for the smaller PTY and the first resize reflows the whole layout.

## Decision

1. `handle_client` splits the connection with `tokio::io::split(stream)` into
   `read_half` and `write_half`. The write half is wrapped in
   `Arc<tokio::sync::Mutex<WriteHalf<_>>>` and every call to `protocol::send`
   goes through `send_locked`, which holds the guard across the whole frame
   (`write_all` **and** `flush`). This applies to output events, attached-mode
   control responses, and the pre-attach responses/snapshot.

2. `harpe_client::pipe::new` takes `Option<u16>` for `cols` and `rows`. Missing
   values are resolved from `crossterm::terminal::size()`; 80x24 is kept only
   as the fallback when there is no controlling terminal (pipes, CI, tests).
   Both `harped new` and `harpe server new` expose `--cols`/`--rows` as plain
   optional flags, so omitting them means "use the current terminal size".

### Note on `tokio::select!`

With the current code each `select!` branch runs its handler to completion
before another branch is polled, so the two handlers are already serialized by
the macro. The mutex does not rely on that detail: it makes the invariant
explicit at the writer, so moving a send into a spawned task cannot reintroduce
interleaved frames.

## Tests

- `daemon::tests::locked_writer_does_not_interleave_messages` uses a
  `tokio::io::duplex(1)` pipe. A one-byte capacity forces `write_all` to yield
  after every byte; eight concurrent senders through `send_locked` must still
  produce eight individually parseable JSON frames with all sequence numbers.
- `pipe::tests::missing_dimensions_use_terminal_size` and
  `pipe::tests::explicit_dimensions_win` pin the resolution order without
  depending on the test runner being attached to a TTY.

## Verification (Windows, 2026-11-25)

- Baseline `cargo test --workspace`: passed before any change (67 tests).
- `cargo test --workspace --all-targets`: exit 0, 70 passed, 0 failed.
  Breakdown: harpe-client 15 unit + 1 integration, harpe-detector 21,
  harpe-emulator 11, harpe-pty 5, harpe-server 5 unit + 5 integration,
  harpe-tui 2 unit + 5 integration.
- `cargo clippy --workspace --all-targets -- -D warnings`: exit 0, no new
  warnings.
- `cargo build --release`: exit 0.

Only the two pre-existing workspace manifest warnings (`authors`, `repository`)
remain. One transient `LNK1104` (locked test executable) occurred during the
first verification attempt; rerunning the same command succeeded unchanged.
