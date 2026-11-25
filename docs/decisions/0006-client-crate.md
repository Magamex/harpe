# 0006 — Shared client crate

Date: 2026-11-25
Status: accepted

## Context

`harpe-server::client` carried a second copy of input translation, rendering
and `attach_view`, while `harpe-tui` had its own copy of the same logic. The
obvious fix — making `harpe-server` depend on `harpe-tui` — is impossible:
`harpe-tui` already depends on `harpe-server`, so Cargo rejects the cycle.

The task description also listed `harpe-server` as a **normal** dependency of
the new `harpe-client` crate, together with `harpe-server -> harpe-client`.
That is the same cycle one level down. It was verified empirically in this
workspace with a two-crate probe:

```
error: cyclic package dependency: package `a v0.1.0` depends on itself. Cycle:
package `a`
    ... which satisfies path dependency `a` of package `b`
    ... which satisfies path dependency `b` of package `a`
```

Cargo does allow cycles that go through **dev-dependencies**, but not through
two normal dependencies. The design below is therefore the closest compilable
version of the requested refactor.

## Decision

Create `harpe-client` as the single owner of client-side presentation and pipe
code. Both `harpe-server` and `harpe-tui` depend on it normally; no crate
depends on `harpe-tui` except binaries/tests, and `harpe-client` has no normal
dependency on `harpe-server`.

Final dependency direction (arrows mean "depends on"):

```
harpe-tui   ----> harpe-client ----> harpe-emulator
    |                   |    \----> harpe-pty
    |                   |
    +----> harpe-server \------> protocol (owned by harpe-client)
                    |
harpe-server -------+ (client + protocol + SCROLLBACK_LIMIT are re-exports)

harpe-client --(dev only)--> harpe-server   [conformance test; legal dev cycle]
```

More precisely:

```
harpe-client  -> harpe-emulator, harpe-pty, ratatui, crossterm, anyhow,
                 serde, serde_json, tokio, base64
harpe-server  -> harpe-client, harpe-emulator, harpe-pty, tokio, serde,
                 serde_json, anyhow, uuid, clap, ratatui, crossterm, base64
harpe-tui     -> harpe-client, harpe-server, harpe-emulator, harpe-pty,
                 ratatui, crossterm, anyhow, serde, serde_json, clap, tokio
```

### Module move

| `harpe-client` module | Source of truth |
|---|---|
| `pipe` | `harpe-server/src/client.rs`: `Client`, `request`, `list`, `new`, `stats`, `shutdown` |
| `input` | `harpe-tui/src/input.rs` (the copy that has the table tests) |
| `render` | `harpe-tui/src/render.rs`: backend, `paint_to_ratatui`, `paint_frame`, `RenderStats`, `Renderer` |
| `view` | `harpe-server/src/client.rs`: `attach_view` and terminal restoration helpers |
| `protocol` | moved out of `harpe-server/src/protocol.rs` (see below) |

`harpe-server/src/client.rs` is now only:

```rust
pub use harpe_client::pipe::{list, new, request, shutdown, stats, Client};
pub use harpe_client::view::attach_view;
```

`harpe-tui/src/input.rs` and `harpe-tui/src/render.rs` are re-export shims, so
`harpe_tui::input::*` and `harpe_tui::render::*` keep their old public paths and
`run.rs`/`session.rs` need no changes. `harped/src/main.rs` also compiles
unchanged against `harpe_server::client`.

### Protocol and scrollback ownership

Because `harpe-client` cannot normal-depend on `harpe-server`, the two shared
pieces that lived in `harpe-server` were inverted:

- `protocol.rs` moved into `harpe-client`; `harpe_server::protocol` is a
  `pub use harpe_client::protocol::*;` shim. Its two unit tests moved with it.
- `SCROLLBACK_LIMIT` moved into `harpe-client`; `harpe_server::session`
  re-exports it. Existing integrations that import
  `harpe_server::session::SCROLLBACK_LIMIT` are unaffected.
- `harpe-server` is declared in `harpe-client`'s `[dev-dependencies]`, used
  only by `tests/server_conformance.rs`, which asserts the re-export and the
  wire codec agree with `harpe_pty::recording`. This is the only cycle in the
  graph and Cargo permits it.

`view.rs` uses `harpe_pty::recording::{b64_decode, b64_encode}` for PTY payloads
while `protocol.rs` keeps the direct `base64` implementation; the conformance
test pins both representations together.

### Naming

The renderer's backend is `CrosstermBackend`, the name used by the old server
viewer. `Crossterm28Backend` is kept as a public alias for the old TUI name.
The input module exposes `EXIT_HINT` (TUI name) and `DETACH_HINT` (server name)
as aliases of the same chord.

## Tests preserved

No test was deleted. The four `harpe-server::client` input tests were ported
verbatim into `harpe-client::input::server_compat_tests`, and the seven
`harpe-tui` input/render tests plus the two `harpe-server::protocol` tests are
now under `harpe-client`. One new conformance test was added.

## Licenses

- `harpe-client`, `harpe-server`, `harpe-tui`, `harpe-emulator`, `harpe-pty`:
  MIT OR Apache-2.0 (workspace package license).
- `harpe-server` is MIT OR Apache-2.0 as a dev-dependency too.
- `ratatui` 0.30, `crossterm` 0.28, `tokio` 1.x: MIT.
- `anyhow`, `serde`, `serde_json`, `clap`: MIT OR Apache-2.0.
- `base64` 0.22: MIT OR Apache-2.0 (checked on crates.io, 2026-11-25).
- Transitive: `alacritty_terminal` 0.26 (Apache-2.0), `portable-pty` 0.9 (MIT).

No GPL/AGPL dependency is introduced. Each direct dependency license is noted
inline in `crates/harpe-client/Cargo.toml`.

## Consequences

- Input, rendering and the daemon viewer have one implementation each; bug
  fixes no longer need to be applied twice.
- `harpe-server::protocol` and `harpe_server::session::SCROLLBACK_LIMIT` remain
  source-compatible but are now re-exports.
- Adding a normal `harpe-client -> harpe-server` edge in the future will break
  the build again; the dev-only edge must stay dev-only.

## Verification (Windows, 2026-11-25)

Pre-change (before touching the workspace): `cargo test --workspace` passed
66 tests; `cargo build --workspace` passed. Only the two pre-existing manifest
warnings (`authors`, `repository`) were printed.

After the refactor:

- `cargo build --workspace`: success, exit 0, only the two pre-existing
  manifest warnings.
- `cargo test --workspace --all-targets`: exit 0, 67 passed, 0 failed.
  Breakdown: harpe-client 13 unit + 1 integration, harpe-detector 21,
  harpe-emulator 11, harpe-pty 5, harpe-server 4 unit + 5 integration,
  harpe-tui 2 unit + 5 integration.
- `cargo clippy --workspace --all-targets -- -D warnings`: exit 0, no new
  warnings; only the two pre-existing workspace manifest warnings remain.
