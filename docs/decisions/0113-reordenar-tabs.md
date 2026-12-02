# 0113 — Reordenar tabs

Fecha: 2026-12-02
Estado: implementado; verificado y commiteado en `df56773`

## Contexto

`0110` y `0112` permiten mover paneles entre tabs y workspaces, pero el orden de
los tabs sólo se fija al arrancar (`--tab`) y no se puede cambiar después. `t/T`
recorre los tabs por índice y `m/M`, `<`/`>` usan el orden actual como vecindad;
para agrupar tabs relacionados había que cerrar y recrear.

El orden vive en `Workspace.tabs: Vec<Tab>`; cada `Tab` lleva su `MuxState`
(paneles, foco, layout). Reordenar es una operación pura del árbol: intercambiar
dos elementos y ajustar `workspace.active`, sin tocar sesiones ni daemon. Las
teclas `m/M` (paneles), `<`/`>` (workspaces) y `t/T` (navegación) ya estaban
tomadas; `,`/`.` estaban libres.

## Decisión

1. **`Prefijo + ,` mueve el tab activo una posición a la izquierda;**
   `Prefijo + .` una a la derecha. Sólo sin picker, ayuda, copia, historial ni
   detalle. Sin ciclo: en el primer tab `,` avisa `no hay tab a la izquierda` y
   en el último `.` avisa `no hay tab a la derecha`; un solo tab avisa lo mismo y
   no cambia nada.
2. **Se mueve el tab activo completo:** `name` y su `MuxState` (paneles, foco y
   layout) viajan con él; `workspace.active` pasa a la nueva posición, así que el
   mismo tab sigue activo y sus paneles siguen adjuntos. Los otros tabs conservan
   su orden relativo. No se mueve un tab que no sea el activo ni una selección.
3. **Sin reattach:** el tab activo es el mismo objeto y sus paneles no cambian;
   no hay que desadjuntar ni readjuntar ni redimensionar PTY. Sólo cambian el
   orden del tab bar y las etiquetas visibles.
4. **Después del movimiento, `t/T` cicla con el orden nuevo** (con wrap), y `m/M`
   y `<`/`>` usan los vecinos nuevos. El árbol no cambia de workspace ni de tab
   activo.
5. **Aviso:** sin confirmación; toast `tab <nombre> movido a la posición N`
   (1-based) o el error, y el historial de `0108` lo registra. No hay cambios en
   sesiones, tokens ni `session.list`.
6. **Layout guardado y `0048`:** el orden es el del `Vec`; `s` sigue siendo la
   única escritura y `--restore-layout` restaura el orden guardado. El esquema del
   archivo no cambia.
7. **Sin más alcance:** no se mueve el tab a otro workspace, no se reordena el
   workspace, no se renombra y no se cambia el tab activo por otro. Sin daemon,
   protocolo, modelo, hooks, configuración global ni dependencias.

## Alcance explícito

- Sólo el tab activo del workspace activo; no una selección ni un tab oculto.
- Sólo una posición por pulsación; no se salta al principio o al final ni hay
  wrap.
- No se toca el contenido del tab (paneles, foco, layout) ni sus sesiones.
- No se cambia el workspace activo ni el tab activo por otro.
- No se guarda el layout automáticamente; `s` sigue explícito y el archivo de
  `0048` no cambia de esquema.
- No se altera `t/T`, `m/M`, `<`/`>` ni el picker o los overlays.
- Sin daemon, protocolo, modelo, hooks ni configuración global.

## Tests

- `crates/harpe-tui/tests/tabs.rs` pasa de 12 a 14:
  1. `moving_the_active_tab_keeps_its_state_and_the_new_order`: tres tabs con
     layouts y focos distintos, activo el segundo; mover a la izquierda → queda
     primero, `workspace.active == 0`, su layout y foco intactos y los otros
     conservan su orden relativo; mover a la derecha lo devuelve al medio y el
     activo sigue al tab movido.
  2. `reorder_refuses_the_edges_and_a_single_tab`: el primer tab a la izquierda y
     el último a la derecha fallan sin cambios; un solo tab rechaza ambas; el
     índice activo no cambia en los rechazos.
- `crates/harpe-tui/tests/tab_management.rs` pasa de 16 a 17 con
  `prefix_reorders_the_active_tab_left_and_right`: `Prefijo+,` emite
  `MuxAction::MoveTabLeft` y `.` `MoveTabRight`, sin afectar `m/M`, `<`/`>`,
  `t/T` ni el resto.
- `keys_cli` 3 con la aguja `,/. reordena`; `help_overlay` 6 (cambia la línea, no
  la geometría).
- `picker_filter` 61, `delegated_panel` 5, `delegate` 24, `value` 7, `list` 5,
  `delegate_prune` 2, `delegate_list` 3 y lib de `harpe-tui` 45.
  `OK targets: 110`.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all` en verde (esta vez sin el fallo flaky del
  renderer).

## Verificación (Windows, 2026-12-02)

- tab1 `AAA`, tab2 `BBB,CCC` (even-vertical) y tab3 `DDD`, con tab2 activo:
  `Ctrl+B ,` → `tab tab2 movido a la posición 1`; bar
  `*1 tab2  2 tab1  3 tab3`; tab2 sigue activo con BBB y CCC, su layout y su
  foco; los paneles conservan tamaño y PTY (118x24 antes y después).
- `Ctrl+B .` desde el primero → posición 2; `,` → 1; `,` en el primero avisa
  `no hay tab a la izquierda`; `.` dos veces → posición 3; `.` en el último avisa
  `no hay tab a la derecha`. Un solo tab: ambos avisan y no cambian.
- En el orden nuevo, `t`/`T` recorren con wrap; `m` desde tab1 movió AAA al tab
  siguiente del orden nuevo (tab3) y `M` desde tab2 movió BBB al anterior
  (tab3); `<`/`>` siguen moviendo entre workspaces (`movido a w2/tab2`,
  `no hay workspace anterior`).
- Reordenar a `*1 tab2  2 tab3`, `s` y `y` → `layout guardado`;
  `--restore-layout` restaura `*1 tab2  2 tab3`. Un reordenamiento posterior sin
  `s` no cambia el archivo.
- Con picker, ayuda, historial (lista y detalle) y copia abiertos, `,`/`.` no
  reordenan.
- A 118 y 80 columnas el bar refleja el orden y el foco, y el panel conserva
  tamaño (118x24 y 78x37) y sesión; sin reattach ni resize.

## Consecuencias

- El orden de tabs deja de ser inmutable: se ajusta con dos teclas y el tab activo
  conserva su contenido, foco y layout.
- `t/T`, `m/M` y `<`/`>` operan sobre la vecindad nueva, así que el
  reordenamiento cambia el destino de los movimientos posteriores de forma
  predecible.
- El layout guardado sigue explícito y compatible con `0048`; el orden ya formaba
  parte del `Vec` y no hay campo nuevo.
- No hay reattach ni resize: la operación es puramente de orden y el tab activo
  sigue siendo el mismo objeto.
- Mover el tab a otro workspace, reordenar workspaces o renombrar quedan fuera;
  el `0114` de renombrar es el siguiente.
