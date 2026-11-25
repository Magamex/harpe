# 0001 — Harpe emulator crate

Date: 2026-11-25
Status: accepted

## Context

Harpe needs terminal emulation for PTY-backed panes. Phase 0 selected
`alacritty_terminal` 0.26.0 as a published dependency, without a fork.

## Decision

`harpe-emulator` is the only workspace crate that depends on `alacritty_terminal`.
A private `emulator` module owns the `Term` and the VTE parser. The crate root
defines owned snapshot types and re-exports only `Emulator`.

## Consequences

- Renderers and detectors never import backend types.
- `ScreenSnapshot::version` changes on every mutation so consumers can bound
  redraw work.
- No GPL/AGPL dependency is introduced. `anyhow` is MIT OR Apache-2.0.

## Verification

`alacritty_terminal` 0.26.0 is the latest published version and reports
Apache-2.0 on crates.io (checked 2026-11-25); its checksum matches `Cargo.lock`.
