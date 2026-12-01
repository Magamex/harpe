# 0102 — Inventario accionable

Fecha: 2026-12-01
Estado: implementado; verificado y commiteado en `f2c6361`

## Contexto

`0098` dio al picker una vista de sólo lectura del inventario de `delegate list`:
estado, motivo, hash, costo, paneles, veredicto y nombre del worktree, con `y`
para copiar la ruta. Las filas sin panel —el worktree de un `apply` que nunca se
lanzó, el de un mux que se reinició, el que quedó de un retiro a medias— se veían
pero no se podían accionar: había que salir y ejecutar
`delegate remove --approve`.

Las filas con panel vivo ya tenían su camino: `b` sobre la sesión en la lista del
picker cierra y retira con el token (`0091`/`0096`). El hueco era el resto. La
acción natural es el mismo `harpe_delegate::remove` de la CLI, que ya exige
aprobación, pasa por los guardarraíles y audita `remove`; `0099` además limpia un
residuo vacío sin `.git`.

## Decisión

1. **Sólo filas sin sesión delegada viva.** En el inventario, `b` actúa si el
   worktree de la fila no coincide con ninguna sesión delegada viva de
   `session.list` (comparación por `path_key`: separadores y mayúsculas
   normalizados). Si hay una, se rechaza con un aviso: con token en este mux,
   `panel vivo; usa b en la lista de sesiones`; sin token,
   `panel vivo <id8>; usa harpe server retire <id> --token <token>`. Más de una
   sesión viva sobre la misma ruta también se rechaza por ambigua.
2. **La comprobación se repite antes de borrar.** Al pulsar `y`, el mux relee
   `session.list` y compara antes de llamar al motor; si en ese instante hay un
   panel vivo, no se borra y el aviso queda en el pie del inventario. La ventana
   es mínima; el propio flujo del mux no lanza un panel sobre un worktree
   existente (`apply` se niega), así que el riesgo es un `server delegate` manual
   concurrente.
3. **La tecla es `b`, no `x`.** `b` ya significa «retirar» en la lista de
   sesiones; `x` sigue siendo «cerrar sesión» y no hace nada en el inventario. El
   pie del inventario pasa a
   `b retira · y copia ruta · r recarga · L/Esc vuelve`.
4. **Confirmación `y/N` explícita.** Título `Retirar del inventario`,
   `¿retirar <nombre>? · no tiene panel`, estado de la fila (`aplicada`,
   `en curso`, `con resultado`, `ausente`), ruta completa envuelta con
   `wrap_route` (`0092`) y pie `y borra el worktree · n/Esc vuelve`. `n`/`Esc`
   no tocan nada; `y` ejecuta
   `harpe_delegate::remove(repo, repo/.harpe, worktree, true)`. No se muestra
   token, nota ni handoff.
5. **El resultado se ve en el mismo inventario.** Con `Ok` se recarga (la fila
   pasa a `ausente`), se cierra el modal y el pie muestra `retirada: <nombre>`;
   con error del motor, el modal se cierra, el inventario sigue abierto y el pie
   muestra `no se retiró: <motivo>`, sin borrar. Una fila `sin ruta` no se puede
   retirar (`sin ruta; no se retira`).
6. **Una fila `ausente` se intenta y el motor decide:** `0099` limpia un residuo
   vacío sin `.git`; si el directorio ya no existe, el motor lo rechaza y el pie
   lo muestra; ese caso sigue necesitando `git worktree prune`, que no se
   agrega.
7. **Sin daemon, protocolo ni tokens nuevos.** La acción es local (el motor de
   la CLI); el único tráfico es el `session.list` de comprobación, que ya
   existe. La ayuda `en picker` no cambia porque `b` ya está.

## Alcance explícito

- No se retira desde el inventario una fila con panel vivo, ni siquiera si el
  mux tiene el token: ese camino sigue siendo `b` en la lista de sesiones
  (`session.retire`).
- No se buscan sesiones por id en el inventario: se comparan worktrees; una fila
  sin `worktree` no se toca.
- No se agrega `git worktree prune` ni se limpia un directorio ausente; sólo el
  residuo vacío que ya acepta `0099`.
- No se usa `remove_dir_all`: el motor existente decide qué es un worktree o un
  residuo.
- No se cambia `delegate list`, `value`, `trace`, el daemon, el layout ni los
  tokens en memoria.
- No se persiste nada; el inventario sigue siendo una foto y `r` la recarga.
- Sin modelo, hooks, configuración global, protocolo nuevo ni dependencias.

## Tests

- `crates/harpe-tui/tests/picker_filter.rs` pasa de 54 a 56 con
  `the_inventory_b_confirms_a_row_without_a_panel` (`b` emite
  `InventoryRetire`; título `Retirar del inventario`; `y` emite
  `InventoryRetireConfirmed`; `n`/`Esc` no emiten; `sin ruta` no emite y deja el
  aviso) y `the_inventory_footer_names_b_and_keeps_the_copy_hint` (pie con
  `b retira` y `y copia ruta`).
- `mux_run.rs`: `live_worktree_matches_only_a_live_delegated_session` (normaliza,
  ignora humanas y da `None` sin coincidencia). La lib de `harpe-tui` pasa de 38
  a 39.
- `delegate` sigue en 22 (el motor no cambia); `value` 7, `list` 5,
  `delegated_panel` 5, `keys_cli` 3, `help_overlay` 6, `tabs` 8 y
  `tab_management` 14. Sin archivos nuevos: `OK targets: 109`.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all` en verde.

## Verificación (Windows, 2026-12-01)

- Repo aislado con 7 filas (B/C/F en curso, A aplicada, dos ausentes y una sin
  ruta):
  - A (`aplicada`, sin panel): `L` → `b` → `Retirar del inventario` con
    `¿retirar repo-harpe-a? · no tiene panel`, estado y ruta; `y` →
    `retirada: repo-harpe-a`, fila `ausente`, worktree fuera y
    `git worktree list` sólo el principal.
  - B (en curso, token en este mux): `b` →
    `panel vivo; usa b en la lista de sesiones`, sin confirmación; `b` sobre la
    sesión → retiro con token; el inventario la muestra `ausente`.
  - C (en curso, sin token): `b` →
    `panel vivo 24c74eaf; usa harpe server retire <id> --token <token>` (el pie
    recorta el final); no se borra.
  - Ausente sin directorio: `y` → `no se retiró: el worktree …` (la causa raíz
    va recortada en el pie); no se borra.
  - Ausente con directorio vacío sin `.git`: `y` → `retirada: repo-harpe-hueco`
    y el directorio se limpia (0099 desde el inventario).
  - `sin ruta` → `b` → `sin ruta; no se retira`. Dos sesiones vivas sobre la
    misma ruta → `varias sesiones vivas sobre esa ruta; no se retira`, y no se
    toca nada.
- `n` vuelve sin escribir; `x` no hace nada; `r` recarga; `y` copia
  (`copiado: 55 bytes`, portapapeles idéntico a la ruta). Un panel vivo nunca se
  borró: B sólo desapareció al confirmar `b` en la lista de sesiones; C y F
  siguieron intactos tras sus `b` rechazados.

## Límites

- El pie del inventario es una sola línea: los avisos largos
  (`panel vivo <id>; usa harpe server retire <id> --token …` y el error del
  motor con su causa raíz) se recortan con `…`; lo esencial se lee y la ruta o
  el comando completo no se dibuja.
- Un worktree ausente sin directorio no se puede retirar desde el inventario;
  sigue necesitando `git worktree prune`.
- La comprobación de panel vivo y el borrado no son atómicos; un
  `server delegate` manual concurrente sobre el mismo worktree podría colarse
  (el flujo del mux no lo hace).

## Consecuencias

- El inventario deja de ser una lista de consulta: los worktrees sin panel se
  retiran ahí mismo, con confirmación y el mismo motor auditado de la CLI.
- Los paneles vivos no pierden su camino: `b` en la lista de sesiones sigue
  cerrando y retirando con el token; el inventario sólo señala dónde.
- No se agregan tokens ni protocolo: la seguridad es la comprobación de sesión
  viva, la aprobación y los guardarraíles del motor.
- Un worktree ausente sin directorio sigue necesitando `git worktree prune`;
  guiarlo sería otra pieza.
- Retirar filas vivas desde el inventario exigiría resolver token, cierre y
  ambigüedad; no se mezcla con esta versión mínima.
