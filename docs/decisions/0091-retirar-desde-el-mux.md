# 0091 — Retirar delegaciones desde el mux

Fecha: 2026-12-01
Estado: implementado; verificado y commiteado en `a17997b`

## Contexto

`0086` y `0087` permiten delegar desde el picker: `D` planifica, `y` crea el
worktree, lanza el panel y guarda el token sólo en memoria. `0088` añadió
`delegate list` para saber qué worktrees siguen abiertos. Pero cerrar el
circuito desde el mux no existía: el picker rechazaba cerrar paneles delegados
aunque el token estuviera en memoria (el aviso remitía a `harpe server close`),
no había tecla para retirar el worktree y el mux descartaba el `worktree` que ya
recibía en la respuesta de `session.delegate`.

Alternativa descartada: un método `session.retire` en el daemon, que obligaría
a añadir `harpe-delegate` al servidor y a tocar el protocolo; el daemon ya
expone el cierre con token, que es la única parte que el cliente no puede hacer.

## Decisión

1. **El mux recuerda lo que lanzó.** Mapa en memoria id de sesión →
   `Delegated { worktree, command }`, rellenado con la respuesta de
   `session.delegate` (el `command` es el original del operador, antes de
   inyectar el handoff) y limpiado al cerrar o retirar. No se escribe en el
   layout ni en archivos.
2. **`x`/`X` pueden cerrar paneles delegados** si el token está en memoria; el
   request manda `{token, approve:true}` para delegados y `{id}` para humanos.
   Sin token, el aviso sigue explicando `--token`.
3. **La tecla de retiro es `b` (borrar), no `R`:** `r`/`R` ya es el refresco del
   picker. `b` sólo actúa sobre la fila enfocada si es delegada y con worktree
   conocido; no entra en selección múltiple ni toca filas humanas.
4. **`b` abre una confirmación `y/N`** con título `Retirar delegación`, id corto,
   comando original, ruta del worktree y la frase «cierra el panel y borra el
   worktree»; `n`/`Esc` vuelve sin tocar nada. Nunca muestra token ni handoff.
   Si el mapa no conoce el worktree (panel adjuntado con `--token` en otro mux),
   avisa `worktree desconocido; usa harpe delegate list` y no adivina la ruta.
5. **Con `y`, en este orden:** `session.close {id, token, approve:true}`; si
   falla, no se borra nada. Después
   `harpe_delegate::remove(&repo, &repo/.harpe, &worktree, true)`, el mismo
   motor que la CLI. Si el cierre va bien y el borrado falla, el panel queda
   cerrado, el worktree queda en disco, el aviso lo dice y `list` lo mostrará;
   no se reintenta solo.
6. **Tras retirar** se quitan id, token, entrada del mapa, traza y panel del
   árbol; se readjunta el tab activo y se cierra el picker con
   `delegación retirada: <ruta>`.
7. **No se registra `outcome`:** `value` la deja pendiente si no había veredicto
   (`0089`) y el veredicto sigue siendo humano. Sin protocolo, daemon nuevo ni
   dependencia del servidor hacia `harpe-delegate`.

## Alcance explícito

- No se retira ningún worktree sin panel cerrado ni sin confirmación `y`.
- No se toca `apply`, `plan`, `remove`, `list` ni `value`; se reutilizan tal
  cual.
- No se guardan rutas, comandos ni tokens en el layout: el mapa vive en memoria
  del proceso.
- No se retira un panel delegado sin token; el mensaje indica
  `--token ID=TOKEN`.
- No se muestra la ruta en filas normales del picker; sólo en la confirmación de
  retiro.
- Sin daemon, protocolo, hooks, configuración global ni modelo.

## Tests

- `crates/harpe-tui/tests/picker_filter.rs` pasa de 44 a 45 con
  `b_retires_only_a_delegated_row_after_y`: una fila humana no hace nada; una
  delegada emite la intención; el título es `Retirar delegación`; `n`/`Esc`
  limpian; `y` emite `RetireConfirmed(id)`.
- `keys_cli` 3/3 y `help_overlay` 6/6 con la aguja `b retira` en la tabla
  compartida de `harpe-client`.
- La lib de `harpe-tui` pasa de 31 a 32 con
  `close_params_only_approve_a_panel_with_a_token` y
  `the_retire_confirmation_uses_the_original_command` (el comando inyectado se
  sustituye por el original; un id desconocido da `None`).
- `delegated_panel.rs` sigue en 4 porque el daemon ya cubre el cierre con token.
  Sin archivos nuevos: `OK targets: 109`.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all` en verde.

## Verificación (Windows, 2026-12-01)

- PTY real con daemon y repo aislado: `D` con
  `cmd.exe /k echo @harpe-delegation@` → panel `[ajeno]` y worktree; `list` →
  `en curso · 1 archivos, 28 bytes, 1 paneles`.
- `b` → `Retirar delegación` con `¿retirar 9665984b? y/N`, comando original,
  ruta y «cierra el panel y borra el worktree»; `n` no toca nada.
- `b` seguido de `y` → panel fuera, tab readjunto, aviso de retiro, `list` →
  `ausente` y `activas: 0`; `trace` conserva `cerrar`; el audit queda
  `apply → launch → remove` (orden cierre→borrado).
- Panel adjuntado con `--token` de otro mux: `b` avisa `worktree desconocido` y
  no abre confirmación; `x` cierra el panel (con un segundo panel, por la regla
  del último panel) y el worktree sigue en `list`.
- `X` con un humano y un delegado en un mux de 3 paneles cierra ambos y no
  retira nada; `b` sobre una fila humana no hace nada; `r` sigue refrescando.
- Fuga corregida y reverificada: la línea del comando muestra
  `cmd.exe /k echo @harpe-delegation@`, nunca el texto del handoff.
- Límite conocido: la ruta del modal se recorta sin elipsis si no cabe en el
  ancho (118 columnas); el aviso superior también recorta textos largos. No se
  envuelve sin tocar la geometría del modal.

## Consecuencias

- Delegar y limpiar vuelven a ser dos mitades del mismo flujo, sin salir del
  mux.
- El cierre con token deja de estar bloqueado en el picker: era una limitación
  del cliente, no del daemon.
- El retiro reutiliza el mismo `remove` de la CLI: guardarraíles, `--force` y
  auditoría no se duplican.
- El mapa es por ejecución: tras reiniciar el mux, `b` no conoce el worktree y
  el operador usa `list` y `remove`. Un `session.retire` en el daemon sería otro
  slice con protocolo nuevo, no una adivinanza de rutas.
- Un borrado fallido tras cerrar el panel deja el worktree en disco y lo dice,
  sin estado intermedio silencioso.
