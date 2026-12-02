# 0106 — Filtro del inventario

Fecha: 2026-12-01
Estado: implementado; verificado y commiteado en `33d73f7`

## Contexto

`0098` dio al picker un inventario de hasta `MAX_LIST_ROWS` (40) filas con `j/k`
y una ventana. `0102` habilitó retirar las filas sin panel y `0104` el detalle de
avisos. Con más de una docena de delegaciones, recorrer la lista para encontrar
un worktree por estado, nombre, motivo o veredicto es lento, y las filas
`ocultas` del resumen no se pueden alcanzar. El picker ya tiene una barra de
filtro con gramática para sesiones, pero el inventario es otra lista: una
subcadena literal es predecible y suficiente.

## Decisión

1. **`/` (con el detalle de `0104` cerrado) abre una barra de una línea.** Cada
   carácter filtra en vivo las filas cuya cadena compuesta contiene la consulta,
   sin distinguir mayúsculas: estado, motivo, hash corto, veredicto, ruta y
   nombre del worktree. Sin prefijos, negación ni gramática.
2. **Con la barra abierta:** los caracteres escriben (tope 40), `Backspace`
   borra, las flechas mueven por las visibles, `Enter` cierra y conserva, `Esc`
   limpia y cierra. `j`/`k` son texto mientras la barra está abierta; `b`, `y`,
   `r`, `i`, `L` también.
3. **La consulta se conserva al recargar (`r`)**, no al reabrir: `L` desde cero
   empieza sin filtro, y cerrar con `L`/`Esc` la limpia.
4. **Foco y acciones sobre lo visible:** `j`/`k` y las flechas recorren sólo las
   filtradas; `b` retira y `y` copia la fila enfocada; si no hay filas,
   `Sin coincidencias`, `b`/`y` no hacen nada y el cursor queda en 0.
5. **El conteo se ve:** título `Delegaciones · <visibles>/<total>` con consulta;
   pie `filtro: <consulta>` (o `Enter aplica · Esc limpia` mientras se edita).
   El detalle de `0104` tiene prioridad: si está abierto, `/` no se abre.
6. **Sólo presentación:** no se toca `delegate list`, el motor, el audit, el
   daemon ni el protocolo; la consulta no se persiste. El tope de 40 y `ocultas`
   siguen informando lo que `list` no devolvió.
7. **Sin teclas globales nuevas**, modelo, hooks, configuración global ni
   dependencias.
8. **Ajuste posterior del foco:** `r` conservaba el filtro pero perdía el foco
   (volvía a 0). Ahora recuerda la fila por su ruta (o por
   `candidate`+estado+motivo en `sin ruta`), la recupera si sigue visible y hace
   clamp si desapareció; `L` desde cero sigue en 0.

## Alcance explícito

- El filtro es literal y único: no hay `-` para excluir, prefijos ni varias
  cláusulas.
- No se filtra por columnas separadas; la consulta busca en la cadena compuesta.
- No se agrega paginación ni se supera el tope de 40 de `list`.
- No se muestran ni filtran notas, tokens ni handoff.
- No se persiste la consulta entre inventarios ni en el layout.
- No se toca el detalle de `0104` ni la acción de `0102`; se aplican a lo
  visible.
- Sin daemon, protocolo, modelo, hooks ni configuración global.

## Tests

- `crates/harpe-tui/tests/picker_filter.rs` pasa de 58 a 60:
  1. `slash_filters_the_inventory_by_state_name_reason_and_route`: 3 filas
     (`con resultado`, `ausente`, `sin ruta`); `/` abre; `ausente` deja una;
     `Enter` cierra y conserva; `Esc` limpia; las búsquedas por nombre, motivo y
     hash dan la fila esperada; sin coincidencias = 0.
  2. `the_filtered_inventory_keeps_b_and_y_on_the_visible_row_and_r_keeps_the_query`:
     filtrar a una, `b` emite `InventoryRetire` de esa fila y `y` copia su ruta;
     `r` conserva la consulta y el foco; `L` la limpia; con la barra abierta
     `b`/`y`/`r` son texto.
- `mux_run.rs`: `inventory_lines` distingue `Sin coincidencias` (filtro con
  total > 0) de `Sin delegaciones` (informe vacío).
- `delegate_prune` 2, `delegate_list` 3, `delegated_panel` 5, `delegate` 24,
  `value` 7, `list` 5, `keys_cli` 3 y `help_overlay` 6 sin cambios.
  `OK targets: 110`.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all` en verde.

## Verificación (Windows, 2026-12-01)

- Inventario de 7 filas: `L` → `/` → `ausente` → título `Delegaciones · 2/7`,
  pie `filtro: ausente · Enter aplica · Esc limpia`; `Enter` conserva; `j`/`k`
  recorren las 2; `b` abre el modal; `y` → `no se retiró: …` cuando el
  directorio no existe; `r` mantiene el filtro.
- Con `aplicada` (4/7): `b` retira una; `r` → `3/7` y la fila desaparece de la
  vista, con el filtro conservado.
- Por nombre `repo-harpe-d` → `1/7`; por motivo `explorar` → `7/7`; por hash
  `dd9b80db` → `7/7`. Consulta sin coincidencias → `0/7`, `Sin coincidencias`,
  `b`/`y` no hacen nada y el cursor queda en 0.
- Con la barra abierta, `jbyriL` se escriben como texto
  (`filtro: ausentejbyriL`); las flechas mueven; `Esc` limpia y devuelve la
  lista.
- Con el detalle de `0104` abierto, `/` no hace nada; al cerrar, el pie vuelve y
  `/` abre.
- A 118 y 80 columnas la barra, el título y las filas no se pisan; el pie con
  filtro es `filtro: ausente` y sin filtro
  `b retira · y copia ruta · r recarga · L/Esc vuelve`.
- Ajuste posterior: con el cursor en la segunda fila, `r` lo conserva y `y`
  copia esa ruta; al retirarla, cae a una posición válida.

## Consecuencias

- El inventario de 40 filas se vuelve navegable por estado, motivo, nombre o
  hash sin gramática ni tocar `list`.
- Las acciones de `0102` y el detalle de `0104` se aplican a lo visible; lo
  oculto por el filtro no se retira ni se copia por error.
- La consulta vive en el picker y sólo se conserva al recargar; no se persiste
  ni se comparte con la barra lateral o el filtro de sesiones.
- El filtro es literal y no excluye; una gramática por prefijos sería otra
  decisión.
- El inventario queda listo para `0107` (retirar filas vivas): encontrar la fila
  y su panel será un filtro, no un recorrido.
