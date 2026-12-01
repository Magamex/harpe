# 0098 — Inventario de delegaciones en el picker

Fecha: 2026-12-01
Estado: implementado; verificado y commiteado en `d5905ce`

## Contexto

`0088` añadió `harpe delegate list` para responder "¿qué worktrees delegados
siguen abiertos?". La vista vivía sólo en la CLI: el picker muestra sesiones
vivas (con `[delegado]`), pero no los worktrees huérfanos —panel cerrado, mux
reiniciado, retiro a medias— ni el candidato, motivo, costo o veredicto. El
operador tenía que abrir otra terminal justo cuando limpiaba el mux.
`0096`/`0097` expusieron `worktree` y `repo` para filas vivas; el inventario
cubre lo que no tiene fila.

## Decisión

1. **`L` con el filtro cerrado emite `PickerInput::Inventory`.** El mux llama a
   `harpe_delegate::list(repo/.harpe)` y pasa una vista compacta al picker. Es
   una foto: no se refresca sola; `r` la rehace y `L`/`Esc` vuelven. El picker
   sigue sin leer archivos.
2. **Una línea por delegación, acotada al ancho:**
   `estado · nombre · motivo · hash corto · archivos/bytes · paneles · veredicto`,
   con `flat_bounded`; el hash ocupa 8 caracteres o `no legible`; el nombre es
   el basename del worktree o `sin ruta`. La primera línea resume
   `N delegaciones · A abiertas · U ausentes · O ocultas` (más `· S sin ruta` si
   `S > 0`; si no cabe, se usa `deleg`); al final van los avisos del informe.
   Nada de notas, tokens ni handoff.
3. **La ruta completa no se dibuja** (70 columnas): `y` sobre una fila copia la
   ruta completa al portapapeles, la misma de `list` y válida para
   `delegate remove`/`outcome`; una fila `sin ruta` o el resumen no copian. El
   pie muestra `copiado: N bytes` o el error acotado (el toast queda debajo del
   overlay).
4. **Navegación:** `j`/`k` o flechas con ventana y clamp; `r` recarga; `L`/`Esc`
   vuelven a la lista de sesiones. Sin `Enter`, selección múltiple, retiro ni
   veredicto desde aquí: `b` y `V` siguen actuando sobre filas vivas.
5. **La ventana hereda el orden y el tope de `list`** (prioridad y
   `MAX_LIST_ROWS`); el resumen informa `ocultas`. Un audit ausente da
   `Sin delegaciones`, no un error.
6. **La ayuda del picker gana `L`.** La línea `en picker` pasa a
   `/ filtra · - excluye · D delega · b · V · L` (58 caracteres) y
   `harpe keys --view mux` la imprime igual; el pie del inventario explica
   `y copia ruta`. El título es `Delegaciones`.
7. **Sin cambios en el resto.** No se tocan `list`, `value`, `trace`, el daemon
   ni el protocolo; sin teclas nuevas fuera del picker, sin persistencia ni
   filtro propio.

## Alcance explícito

- No se retira, valora ni cierra nada desde el inventario; sólo se lee y se
  copia.
- No se muestra la ruta completa en la lista (sólo el basename); `list --text`
  sigue siendo la vista completa.
- No se filtra por estado dentro del inventario: se recorre la lista ordenada y
  acotada que ya calcula `list`.
- No se refresca solo: es una foto; `r` la rehace.
- No se copia el bloque completo, sólo la ruta de la fila enfocada.
- No se muestra nada de sesiones humanas.
- Sin daemon, protocolo, modelo, hooks ni configuración global.

## Tests

- `crates/harpe-tui/tests/picker_filter.rs` pasa de 52 a 54 con
  `l_opens_the_delegation_inventory_and_returns` (`L` emite Inventory; `j`/`k`
  y flechas mueven y clampean; `r` vuelve a pedir; `L` y `Esc` cierran; título
  `Delegaciones`) y `y_copies_the_full_route_from_the_inventory` (Copy con la
  ruta completa; `sin ruta` y vista vacía no emiten; pie `copiado: 42 bytes`).
- `mux_run.rs`:
  `inventory_lines_keep_the_summary_the_row_and_the_copyable_route` (resumen;
  fila con estado, nombre, motivo, hash, archivos, paneles y veredicto; la ruta
  completa no se dibuja pero queda para copiar; `sin ruta` sin ruta; línea ancha
  con `…`; vacío con `Sin delegaciones`; un resumen de dos cifras cabe con
  `deleg`). La lib de `harpe-tui` pasa de 37 a 38.
- `harpe-delegate/tests/list.rs` sigue en 5; `keys_cli` 3 con la aguja `V · L`;
  `help_overlay` 6; `delegated_panel` 5. Sin archivos nuevos:
  `OK targets: 109`.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all` en verde.

## Verificación (Windows, 2026-12-01)

- PTY real con una delegación viva y otra retirada a mano: `L` → título
  `Delegaciones`, resumen
  `2 delegaciones · 1 abiertas · 1 ausentes · 0 ocultas` y filas
  `en curso · repo-harpe-viva · explorar · dd9b80db · 1/28 B · 1 panel…` y
  `ausente · …`; el nombre se ve completo y el final recorta con `…`.
- `y` sobre la fila viva copia la ruta completa (`…\repo-harpe-viva`, 59 bytes),
  idéntica a `list --text`; el pie muestra `copiado: 59 bytes`; la ruta pegada
  funciona en `delegate remove --worktree … --approve`. Una fila `sin ruta` no
  copia.
- `r` tras borrar un worktree actualiza el resumen y las filas; `L`/`Esc`
  vuelven; `b` y `V` siguen funcionando sobre la fila viva.
- Con el filtro abierto, `L` escribe `L` en la consulta y no abre el inventario.
- Sin audit: `0 delegaciones · …` y `Sin delegaciones`. Con 46 filas:
  `46 delegaciones · 1 abiertas · 45 ausentes · 6 ocultas`. A 80 columnas,
  resumen, filas y pie no se pisan.
- Ajustes de presentación posteriores: la fila se reordenó para que el nombre
  sobreviva al recorte; el resumen es más corto con `deleg` si hace falta; y un
  vacío muestra `Sin delegaciones`. Se reverificó en PTY.

## Consecuencias

- El picker ve todo el inventario, no sólo las sesiones vivas: worktrees
  huérfanos, candidatos, costos y veredictos sin salir del mux.
- La ruta se copia con una tecla y sirve directamente para
  `delegate remove`/`outcome`; no se dibuja porque no cabe.
- El inventario es de sólo lectura: las acciones destructivas siguen en `b`,
  `V` y la CLI, con sus confirmaciones.
- La ventana no crece: usa el mismo modal y el tope de `list`, y el resumen avisa
  de lo oculto.
- Retirar desde el inventario exigiría un mapa fila→panel/token y una
  confirmación; sería otra decisión.
