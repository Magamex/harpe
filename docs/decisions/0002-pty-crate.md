# 0002 — Harpe PTY crate

Date: 2026-11-25
Status: accepted

## Context

Harpe needs a native PTY boundary for panes and for reproducible recordings.
Phase 0 selected `portable-pty` 0.9.0 as a published dependency, without a fork.
The recording format from the spike must stay readable by existing tooling.

## Decision

`harpe-pty` owns child process launch, the PTY master and one reader thread.
The reader forwards raw chunks over an mpsc channel and answers CPR/DA queries
so TUIs do not hang under ConPTY. `recording.rs` owns the JSONL event schema
(`start`, `output`, `resize`, `end`) with base64-encoded output bytes.

On Windows, `.cmd`/`.ps1` shims (including extensionless names that resolve to
those extensions in `PATH`) are launched through `cmd.exe /c`. `shutdown`
polls the child within the caller's timeout: once the child exits, the master
is released so ConPTY closes its output pipe and the reader can finish. If the
reader stays blocked, its thread is detached rather than joined forever.

## Licenses

- `harpe-pty`: MIT OR Apache-2.0 (workspace package license).
- `portable-pty` 0.9.0: MIT (crates.io, checked 2026-11-25).
- `base64` 0.22.1: MIT OR Apache-2.0 (crates.io, checked 2026-11-25).
- `anyhow`, `serde`, `serde_json`: MIT OR Apache-2.0 (workspace dependencies).

No GPL/AGPL dependency is introduced.

## Consequences

- Consumers only see owned chunks and `Event` values; backend PTY types stay
  private to this crate.
- `try_recv`, `size`, `reader_done` and `events` are non-blocking inspection
  points; only `shutdown` waits, and always with a bound.
- Recordings remain compatible with the spike's JSONL schema.

## Verification

- `cargo test -p harpe-pty`: 5 passed, 0 failed. With `--nocapture` no skip
  message was printed, so the `opencode` shim resolution path was exercised.
- `cargo clippy -p harpe-pty --all-targets -- -D warnings`: clean.
- `cargo build --workspace`: succeeds. Cargo reports pre-existing workspace
  manifest warnings for unused workspace dependencies/fields.
