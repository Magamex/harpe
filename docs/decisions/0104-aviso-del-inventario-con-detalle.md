# 0104 — Aviso del inventario con detalle

Fecha: 2026-12-01
Estado: implementado; verificado y commiteado en `0522166`

## Contexto

`0098`/`0102`/`0103` dejaron el pie del inventario (`L`) como una sola línea.
`set_inventory_notice` acota el aviso a 160 caracteres, pero el modal mide 70 (68
interiores): mensajes como el de `panel vivo` con el comando completo o el error
de una ruta larga se recortaban con `…` y perdían el comando, el id o la causa.
El toast de `0095` no sirve: vive cuatro segundos y el operador está dentro del
overlay.

La ventana del inventario usa las 14 líneas del modal; el pie es la última. No
hay espacio para una segunda línea sin quitar una fila, y el aviso completo
tampoco entra en dos líneas a 80 columnas. La salida es dejar el pie como
resumen y pedir el detalle a demanda.
## Decisión

1. **El pie muestra una forma corta y anuncia el detalle:**
   `inventory_footer(width)`; si el aviso entra en el ancho, se muestra tal cual
   (un aviso corto no gana sufijo); si no, se acota con `flat_bounded` al ancho
   menos ` · i detalle` y se agrega ese sufijo. Nunca supera el ancho interior ni
   toca la ventana de filas.
2. **`i` abre un modal de detalle:** en el inventario, `i` (con aviso presente)
   abre `inventory_detail` con el texto completo, envuelto por caracteres al
   ancho interior (no parte UUID ni comando). Título `Aviso · detalle`, mismas
   14 líneas, reemplaza la lista; el pie pasa a `y copia · i/Esc vuelve`.
3. **`y` en el detalle copia el texto completo:** emite `PickerInput::Copy` con
   el aviso original, cierra el detalle y el pie muestra `copiado: N bytes`,
   igual que la copia de ruta. `i`/`Esc` vuelven sin copiar.
4. **El detalle no altera las acciones:** cerrado, `b` retira la fila sin panel,
   `y` copia la ruta, `r` recarga y `L`/`Esc` vuelven. Con el detalle abierto sólo
   `y`, `i` y `Esc` actúan; las demás se ignoran.
5. **El aviso sigue acotado a 160 caracteres** y aplanado en
   `set_inventory_notice`; el detalle no lee del motor ni del portapapeles, sólo
   muestra y copia ese texto. Sin historial: el último reemplaza al anterior.
6. **Geometría intacta:** 14 líneas, la lista no pierde altura, el detalle
   reutiliza el rectángulo y el cursor se conserva.
7. **Sin teclas globales ni estado nuevo.** Sin daemon, protocolo, modelo,
   hooks, configuración global ni persistencia. `keys_cli`/`help_overlay` no
   cambian (`i` es contextual y el pie lo anuncia).

## Alcance explícito

- No se agrega una segunda línea fija ni se reduce la ventana de filas.
- No se acortan los mensajes de `0102`/`0103`: el texto completo sigue existiendo
  y se muestra a demanda.
- No se copia automáticamente al abrir el detalle; `y` es explícito.
- No se agrega scroll: el aviso está acotado a 160 y entra en las 12 líneas
  interiores a 80/118 columnas; en una terminal muy angosta se recorta al ancho
  como cualquier texto.
- No se toca el toast (`0095`), el listado, `value`, `trace` ni el motor.
- No se persiste el aviso ni el detalle.
- Sin daemon, protocolo, modelo, hooks ni configuración global.

## Tests

- `crates/harpe-tui/tests/picker_filter.rs` pasa de 56 a 58:
  1. `a_long_inventory_notice_is_short_and_i_opens_the_full_detail`: con aviso
     largo, `inventory_footer(60)` ≤ 60, contiene `i detalle` y conserva el
     inicio; `i` abre el detalle completo; `Esc` cierra y el inventario sigue; un
     aviso corto no lleva sufijo.
  2. `the_detail_copies_the_full_notice_and_leaves_the_row_window`: con el
     detalle abierto, `y` emite `Copy` con el aviso completo y lo cierra;
     `b`/`r` no emiten mientras está abierto; al cerrar, `b` vuelve a emitir
     `InventoryRetire` y el cursor no cambió.
- `delegate_prune` 2, `delegate_list` 3, `delegated_panel` 5, `delegate` 24,
  `value` 7, `list` 5, `keys_cli` 3 y `help_overlay` 6 sin cambios. `verify-all`
  sigue en 110 targets.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all` en verde.

## Verificación (Windows, 2026-12-01)

- Con un panel delegado de otro mux sin token: `b` → pie corto
  `panel vivo 39e7d5b5; usa harpe server retire 39e7d5b5-0… · i detalle`; `i` →
  `Aviso · detalle` con el texto completo
  `panel vivo 39e7d5b5; usa harpe server retire 39e7d5b5-0c68-4905-b3c3-41882e511ef6 --token <token>`
  (UUID y comando enteros, 2 líneas); `y` → `copiado: 97 bytes` y el
  portapapeles contiene exactamente ese aviso.
- A 80 columnas, error de ruta larga: pie
  `no se retiró: el worktree C:\… · i detalle`; `i` → causa completa en 2 líneas
  (`no es un residuo vacío auditado; no se borra`); `i`/`Esc` vuelven.
- Aviso corto `retirada: repo-harpe-a`: entero y SIN `· i detalle`; pulsar `i`
  igual abre el detalle.
- Con el detalle abierto, `b`/`r`/`L` no hacen nada; `y` copia (22 bytes) y
  cierra; al volver, `b` retira una fila sin panel y `y` copia la ruta
  (55 bytes).
- La lista no pierde altura (mismas filas al volver) y el cursor se conserva.

## Consecuencias

- El pie deja de ser el único lugar del aviso: la forma corta cabe siempre y el
  detalle conserva comando, id y causa completos.
- No se pierde una fila ni se cambia el alto de 14; el detalle reutiliza el
  modal.
- El operador puede copiar el comando completo sin salir del inventario.
- Los mensajes de `0102`/`0103` no se recortan por diseño; se muestran completos
  a demanda.
- Un detalle mayor o un historial sería otra decisión: hoy es un único aviso
  acotado, sin scroll.
