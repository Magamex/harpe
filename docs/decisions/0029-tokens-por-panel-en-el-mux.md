# 0029 — Flujo propio, slice 15: tokens por panel en el mux

Fecha: 2026-11-27
Estado: implementado; verificado y commiteado en `c810d78`

## Contexto

`0028` dejó un contrato de daemon completo: `session.delegate` abre un PTY en un
worktree aislado y entrega un token por panel que no aparece en `session.list`.
El visor independiente ya sabe adjuntar con `harpe server attach --token`, pero
el mux no: el picker veía el panel delegado, intentaba `session.attach` sin
token y fallaba. El punto abierto era dónde vive el token del cliente y qué
significa «panel ajeno» en una vista con varios paneles.

## Decisión

1. **El token lo entrega quien lanza el mux.** `harpe mux` acepta un flag
   repetible `--token ID=TOKEN`, antes de los ids finales. Se valida en la CLI
   antes de conectar y de entrar en modo raw, sólo vive en memoria y no se
   escribe en archivos,
   `session.list`, títulos ni avisos. Un id duplicado, un token vacío, con
   espacios, con `=` o de más de 256 caracteres se rechaza; el mensaje de error
   nunca reproduce el token.
2. **La vista pública añade una señal, no una credencial.** `SessionInfo`
   incorpora `delegated: bool` con `#[serde(default)]`. Es un dato no secreto
   que permite al cliente decidir; el token sigue apareciendo una sola vez en
   `session.delegate` y nunca en la respuesta pública ni en la auditoría. El
   resto del protocolo no cambia.
3. **Sin token no hay panel.** Un panel delegado sin token se omite del picker
   y se poda de todos los tabs al arrancar, con un aviso acotado. Si no queda
   ningún panel adjuntable, el mux termina antes de tomar la terminal. Esto
   evita que el primer `session.attach` falle a mitad del arranque.
4. **Delegado significa ajeno, incluso con token.** El título distingue
   `[delegado]` (habilitado), `[ajeno]` (sin confirmar) y `[sin token]`. La
   primera tecla, pegado o evento de mouse con datos hacia un panel ajeno se
   descarta y abre un aviso `y/N`; `y` o `Enter` lo habilita. `n` o cualquier
   otra tecla lo descarta. La habilitación dura sólo esa ejecución del mux: se
   recalcula con cada `session.list` y desaparece si el panel se va.
5. **Las sesiones humanas no cambian.** Siguen usando el pipe local sin token,
   sin avisos y sin marcas. Shift+PageUp/PageDown sigue siendo scroll local y
   no pide confirmación porque no llega al PTY. El resize, el foco y los tabs
   conservan su comportamiento anterior.
6. **La autoridad sigue en el daemon.** El mux envía el token en `session.attach`
   y el daemon autoriza los eventos `input`/`resize` de esa conexión. Este slice
   no añade scopes, no hereda credenciales, no instala hooks, no escribe
   configuración global y no llama a un modelo. Cerrar un panel delegado sigue
   siendo una acción de CLI con `--approve`; el mux no lo cierra.

## Interfaz

```powershell
.\target\release\harpe.exe mux --token panel-1=abc --tab 'work:panel-1,humano'
```

El flag `--token` se puede repetir una vez por panel. Los ids que no tengan
token y estén delegados se omiten con un aviso. En un panel ajeno, la primera
interacción muestra `Teclear en <id>? y/N · sólo esta sesión`.

## Alcance explícito

- Pasar tokens por argumentos de proceso los hace visibles al sistema operativo
  local durante la ejecución. El cliente no los copia a logs, archivos ni
  respuestas; el mecanismo es para una máquina de un solo usuario, igual que el
  pipe local. No se intenta un archivo de tokens porque eso sí sería persistente.
- `PanelTrust` no decide permisos: sólo representa la confirmación humana de
  esta sesión. El daemon puede rechazar igualmente un token equivocado.
- No hay distinción entre «propio» y «ajeno» según quién creó el panel: todo
  panel delegado es ajeno hasta que una persona lo habilita en el mux.
- No hubo llamada a modelo. La comprobación interactiva con OpenCode y la
  verificación automática quedaron registradas antes del commit `c810d78`.

## Tests

- `crates/harpe-tui/tests/panel_trust.rs`: 8 tests (parseo acotado sin eco del
  secreto, sesión humana, confirmación única, panel sin token, refresco de
  observaciones, ayuda de la CLI y rechazo antes de conectar).
- `crates/harpe-tui/src/mux_run.rs`: 3 tests unitarios nuevos (poda con foco
  válido, picker filtrado y primera tecla confirmada).
- `crates/harpe-tui/tests/delegated_panel.rs`: la prueba de extremo a extremo
  comprueba que `session.list` marca el panel delegado, marca la sesión humana
  como no delegada y sigue sin filtrar el token.
- `crates/harpe-tui/tests/agents_dashboard.rs`: el constructor de `SessionInfo`
  incluye el campo nuevo.

## Verificación (Windows, 2026-11-27)

- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
  -D warnings`, `cargo test --workspace -j 1` y `cargo build --release`: en
  verde, con `CARGO_TARGET_DIR` aislado.
- `scripts/delegated-panel-check.ps1`: 22 checks de extremo a extremo en verde.
  La primera ejecución tuvo un fallo intermitente en el envío a un hijo
  `cmd.exe /c echo`, que termina antes del envío; la repetición terminó con
  `DELEGATED PANEL CHECK OK`.
- `git diff --check`: sin errores. No se hizo ninguna llamada a modelo ni turno
  real de OpenCode.

## Consecuencias

- El mux ya puede mostrar paneles delegados sin romper el arranque y hace
  visible la diferencia entre una sesión humana y un panel ajeno.
- La comprobación interactiva con OpenCode y la revisión humana quedaron
  registradas; verificado y commiteado en `c810d78`.
