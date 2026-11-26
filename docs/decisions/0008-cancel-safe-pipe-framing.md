# 0008 — Cancel-safe framing on both ends of the pipe

Date: 2026-11-26
Status: accepted

## Context

After the writer serialization in 0007, the interactive attach still died during
a resize with:

```
invalid JSON message: gICAg...==","event":"output","offset":1412581}
expected value at line 1 column 1
```

The message started in the middle of a base64 payload. `attach_view` wraps
`client.next_event()` in a 16 ms `tokio::time::timeout`, and `next_event` used a
fresh `String` on every iteration together with
`AsyncBufReadExt::read_line`. Tokio documents `read_line` as **not cancel
safe**: when the future is cancelled, partially read bytes are not guaranteed
to remain in the buffer, and the current implementation replaces it with an
empty string. A resize produces a large output frame; the timeout cancelled a
read in the middle of that frame, the prefix (`{"data":"...`) was lost, and the
next read returned only the tail of the line.

`handle_client` had the same pattern on the other end: `line.clear()` at the
top of the loop plus `read_line` inside `tokio::select!`. If an output chunk
won the race against a partially received client frame, the prefix of an
`input`, `resize` or `detach` message was dropped.

## Decision

1. `protocol::receive` reads with `read_until(b'\n', &mut Vec<u8>)`, which is
   cancel safe, and removes a completed frame from `buf` with
   `std::mem::take`. The caller must reuse the same buffer across calls so a
   partial frame can be completed on the next read.
2. `harpe_client::pipe::Client` owns `pending: Vec<u8>` for `next_event`.
   Request/response calls keep using a local buffer because they are not timed
   out.
3. `handle_client` keeps `line: Vec<u8>` across iterations, no longer clears it
   on entry, and parses only after a complete `\n` is present.

## Tests

- `protocol::tests::partial_line_survives_a_cancelled_read` writes one JSON
  frame in two halves separated by 40 ms and applies a 5 ms timeout like the
  viewer does. Before the fix it failed with
  `invalid JSON message: "output","offset":1412581}`; now it reassembles the
  full message.
- `daemon::tests::locked_writer_does_not_interleave_messages` was adapted to
  the new `receive` signature and still checks eight concurrent frames on a
  one-byte pipe.

## Verification (Windows, 2026-11-26)

- `cargo test --workspace`: exit 0, 71 passed, 0 failed.
- `cargo clippy --workspace --all-targets -- -D warnings`: exit 0, no new
  warnings.
- `cargo build --release`: exit 0; `target/release/harped.exe` and
  `target/release/harpe.exe` rebuilt.

Only the two pre-existing workspace manifest warnings (`authors`, `repository`)
remain. One transient `LNK1104` (locked test executable) occurred during a
verification attempt; rerunning the same command succeeded unchanged.
