# 0012 — Binario único y CI en tres sistemas

Fecha: 2026-11-26
Estado: aceptado (implementado y verificado localmente en Windows; CI
configurada para tres plataformas; commiteado en `ce43404`)

## Contexto

El repo tenía dos binarios con superficies solapadas: `harped` (daemon y CLI
de control) y `harpe` (visor, replay y CLI de control). `harpe` ya exponía todos
los subcomandos bajo `harpe server`, pero los scripts y el README seguían
usando `harped`. Además, las pruebas de integración usaban `cmd.exe` y
`ping -n`, así que no podían correrse en macOS ni Linux. El slice siguiente del
MVP pide un solo binario y CI en Windows, macOS y Linux.

## Decisión

1. **Un solo binario: `harpe`.** Se eliminan `crates/harpe-server/src/main.rs`
   y el `[[bin]] harped`. El daemon se inicia con `harpe server serve`; el
   resto de la CLI de control queda bajo `harpe server`. El runtime de `harpe`
   pasa a `multi_thread` con 4 workers para conservar el comportamiento del
   daemon anterior.
2. **Sin shim de compatibilidad.** No se publicó una versión con `harped`, así
   que no se mantiene un alias. Se actualizan `scripts/start.ps1`,
   `scripts/smoke.ps1`, `scripts/soak.ps1`, README y AGENTS.md. Los archivos de
   estado en `target/` (`harped.pid`, `harped.log`) se dejan como están para no
   molestar a un daemon ya arrancado.
3. **Tests de integración portables.** La suite end-to-end del daemon vive en
   `harpe-tui/tests/server.rs` (donde está `CARGO_BIN_EXE_harpe`) y
   reemplaza a `harpe-server/tests/server.rs`. Un helper `shell_command`
   usa `cmd.exe /c` en Windows y `/bin/sh -c` en Unix; los sleeps usan
   `ping -n` en Windows y `sleep` en Unix. `harpe-pty/tests/pty.rs` y
   `harpe-tui/tests/session.rs` aplican el mismo patrón.
4. **CI en GitHub Actions.** `.github/workflows/ci.yml` corre `fmt`, `clippy
   -- -D warnings`, `cargo test --workspace` y `cargo build --release` en
   `windows-latest`, `macos-latest` y `ubuntu-latest`. No hay publicación ni
   firma de binarios en este slice.
5. **Dependencias limpias.** Como `harpe-server` ya no tiene CLI propia, se
   quitan de su `Cargo.toml` las dependencias que solo usaba el binario
   eliminado (`clap`, `ratatui`, `crossterm` y `base64`). La verificación de
   licencias con `cargo-deny` queda para un slice posterior.

## Tests

- `harpe-tui/tests/server.rs`: `harpe --help` expone `view`, `replay`,
  `agents`, `mux` y `server`; `harpe server --help` expone los seis
  subcomandos; ping, ciclo de sesión, reconexión, supervivencia al cerrar el
  cliente y tope de scrollback contra un daemon real.
- Las suites portátiles sustituyen los comandos de Windows por su equivalente
  en `/bin/sh` cuando `cfg!(windows)` es falso.

## Verificación (Windows, 2026-11-26)

- `cargo fmt --all -- --check`: limpio.
- `cargo test --workspace -j 1`: 105 passed, 0 failed. La primera corrida en
  paralelo falló por `os error 5` al crear pipes con dos daemons a la vez; se
  serializó el arranque de daemons con un `Mutex` en la suite.
- `cargo clippy --workspace --all-targets -- -D warnings`: exit 0.
- `cargo build --release -j 1`: exit 0 en `CARGO_TARGET_DIR` aislado; el target
  no contiene `harped.exe`.
- `harpe --help` y `harpe server --help`: exponen todos los comandos; no hay
  referencia a `harped`.
- `scripts\smoke.ps1`: `SMOKE OK` con el daemon iniciado como
  `harpe server serve`.
- `scripts\check.ps1 -NoBuild`: `CHECK OK`.
- La CI queda configurada para los tres sistemas operativos; commiteado en `ce43404`.
