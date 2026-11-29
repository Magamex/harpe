# 0028 — Flujo propio, slice 14: panel delegado con token

Fecha: 2026-11-27
Estado: implementado; verificado y commiteado en `677fb4a`

## Contexto

El slice 13 dejó `harpe delegate apply` imprimiendo el comando que una persona
podría ejecutar, sin crear un panel. El documento base pide en 12.1 un nivel de
confianza por panel, en 12.2 un token por cliente con scopes y confirmación
humana para paneles ajenos, en 12.3 worktrees aislados y en 12.4 contenido ajeno
tratado como dato. Hasta ahora el daemon no tenía tokens ni noción de dueño: el
pipe local daba acceso a cualquier sesión. Este slice conecta la delegación con
un PTY real sin romper a los clientes que sólo usan sesiones humanas.

## Decisión

1. **El daemon crea el panel, no el cliente.** El método nuevo `session.delegate`
   recibe el padre, el worktree, el repo, el motivo, el handoff y el comando.
   Comprueba el motivo, que el handoff esté acotado y presente en el comando, el
   SHA-256 del candidato, los guardarraíles del worktree, la profundidad (≤2) y
   el número de paneles por tarea (≤2). Lanza el PTY en ese worktree y escribe
   una línea de auditoría en `.harpe/delegations.jsonl`, sin token.
2. **Token por panel, fuera de la vista pública.** `SessionManager` guarda el
   token en un mapa aparte. `session.delegate` lo devuelve una sola vez;
   `session.list` no lo expone. Adjuntar, redimensionar, enviar teclas y cerrar
   un panel delegado exigen ese token. Las sesiones humanas conservan el
   contrato anterior del pipe local: no piden token ni aprobación.
3. **`--approve` para lo ajeno.** Lanzar un panel delegado, enviar teclas con
   `session.delegate_send` y cerrarlo requieren aprobación explícita en la
   misma petición. Una vez adjuntado con su token, el evento `input` de esa
   conexión queda autorizado por el token de `session.attach`: el dueño del
   token es el único que puede teclear en ese panel. No hay herencia de
   confianza entre agentes ni tokens de API.
4. **Aislamiento real del proceso.** `PtySession::spawn_with` acepta un `cwd`
   opcional y lo pasa a `CommandBuilder::cwd`. El `spawn` de siempre no cambia.
   Sólo se cambia el directorio del hijo: aquí no se limpia ni se amplía el
   entorno.
5. **Protocolo aditivo.** `session.attach`, `session.resize` y `session.close`
   aceptan campos opcionales (`token`, `approve`). `SessionInfo` no cambia, así
   que `harpe agents`, el mux y los clientes antiguos siguen funcionando. Los
   framing y el buffer cancel-safe de `0008` no se tocan.
6. **CLI espejo.** `harpe server delegate`, `delegate-send`, `close` y
   `attach --token` exponen el mismo contrato. El prompt se lee de un archivo:
   el handoff no se reescribe ni se convierte en instrucción del daemon.

## Interfaz

```powershell
harpe server delegate --parent <id> --worktree <ruta> --repo <ruta> `
  --reason explorar --task <id> --candidate <sha> --prompt <archivo> `
  --approve -- cmd.exe /c opencode

harpe server delegate-send --id <id> --token <token> --approve --data 'texto'
harpe server attach <id> --token <token>
harpe server close <id> --token <token> --approve
```

Métodos del pipe: `session.delegate`, `session.delegate_send`,
`session.attach`, `session.resize` y `session.close`. Los dos primeros son
nuevos; los otros tres sólo añaden campos opcionales.

## Alcance explícito

- El mux todavía no guarda tokens por panel: un panel delegado se adjunta desde
  `harpe server attach`, no desde el picker. Ese trabajo necesita una decisión
  separada sobre dónde vive el token del cliente.
- No hay entorno limpio, negotiation de versión ni scopes distintos de «leer y
  teclear este panel». No se heredan credenciales.
- No se llama a un modelo, no se commitea, no se pushea y no se toca
  configuración global. Retirar el worktree sigue siendo una acción humana con
  `harpe delegate remove --approve`.
- El token se muestra una vez en la salida de `delegate` y nunca se escribe en
  `session.list` ni en la auditoría; guardarlo es responsabilidad de quien
  lanza el panel.

## Tests

- `crates/harpe-server/src/delegation.rs`: 4 tests unitarios (parseo acotado,
  prompt, motivo/candidato y auditoría sin token).
- `crates/harpe-pty/tests/delegated_cwd.rs`: 2 tests (cwd delegado y `spawn`
  heredado sin cambios).
- `crates/harpe-tui/tests/delegated_panel.rs`: 4 tests de extremo a extremo con
  daemon real (worktree y token, teclas con aprobación, límites de profundidad
  y paneles, y rechazo de handoffs inseguros sin crear panel).
- `crates/harpe-tui/tests/server.rs`: la ayuda de `harpe server` incluye los
  nuevos subcomandos.
- `scripts/delegated-panel-check.ps1`: 21 checks de extremo a extremo con el
  binario release, pipe privado y estado bajo `target/`.

## Verificación (Windows, 2026-11-27)

- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
  -D warnings`, `cargo test --workspace -j 1` y `cargo build --release`: en
  verde, con `CARGO_TARGET_DIR` aislado.
- No se hizo ninguna llamada a modelo ni turno real de OpenCode. Verificado y
  commiteado en `677fb4a`.

## Consecuencias

- La delegación ya abre un panel aislado y verificable, con un capabilities
  token que no aparece en la vista pública. El costo y el motivo siguen siendo
  visibles antes de abrirlo.
- El siguiente paso natural es meter el token en el mux sin filtrarlo: el picker
  tendría que distinguir paneles propios de ajenos y pedir confirmación antes
  de teclear en un panel ajeno.
