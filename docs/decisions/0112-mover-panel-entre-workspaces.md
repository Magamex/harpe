# 0112 — Mover el panel enfocado entre workspaces

Fecha: 2026-12-02
Estado: implementado; verificado y commiteado en `302033b`

## Contexto

`0110` agregó `Prefijo+m/M` para mover el panel enfocado al tab siguiente o
anterior dentro del workspace activo. `w/W` cambia de workspace, pero no había
forma de llevar un panel de un workspace a otro sin cerrar la sesión y volver a
abrirla, perdiendo el `PaneMeta`, el foco y el layout del destino.

El árbol de `Workspaces` ya sabía agrupar, mover y podar (`prune_empty`,
`remove_session`, `close_active_tab`), y el daemon no conoce workspaces: mover un
panel entre ellos es puro cliente. Las teclas `m/M` ya estaban ocupadas; `>` y
`<` estaban libres en el prefijo.

## Decisión

1. **Teclas:** `Prefijo + >` mueve el panel enfocado al workspace siguiente y
   `Prefijo + <` al anterior. Sin ciclo: en el último workspace `>` avisa
   `no hay workspace siguiente`; en el primero, `<` avisa
   `no hay workspace anterior`. Sólo sin picker, ayuda, copia, historial ni
   detalle.
2. **Destino: el tab activo del workspace destino.** El `PaneMeta` se quita del
   tab activo del origen y se agrega al final del tab activo del destino. `id`,
   etiqueta y sesión no cambian; el destino conserva su tab activo, layout y foco
   (el movido no roba foco). No se elige un tab concreto.
3. **Origen con más paneles en el tab:** el tab y el workspace origen siguen
   activos; el foco cae al vecino como al cerrar un panel; los paneles se
   readjuntan con `reattach_active`. El movido queda en el workspace destino
   inactivo: se desadjunta y conserva su tamaño hasta que ese workspace se
   active.
4. **Origen con un solo panel en el tab:** se retira el tab; si el workspace
   origen tiene otros tabs, queda activo con un tab vecino; si no, `prune_empty`
   retira el workspace y el workspace destino pasa a activo, con `attach_tab` y
   resize normal. El árbol mantiene su invariante de al menos un workspace, un tab
   y un panel.
5. **Destino inválido o duplicado:** si el tab activo del destino ya contiene esa
   sesión, no se mueve (`la sesión ya está en ese workspace`); si no hay
   workspace siguiente o anterior, se avisa y no se toca nada. El destino nunca es
   el activo salvo cuando el origen se retira; entonces el foco es el que el
   destino ya tenía.
6. **Aviso y layout:** sin confirmación; toast `movido a <workspace>/<tab>` (o el
   error) y el historial de `0108` lo registra. El layout guardado no se actualiza
   solo: `s` sigue siendo la única escritura y `--restore-layout` restaura lo
   guardado. El esquema de `0048` no cambia.
7. **Sin daemon ni resize nuevo:** no hay llamadas al daemon; `session.list`,
   tokens y paneles no cambian. El resize es el de `reattach_active`/`attach_tab`
   que ya existe.

## Alcance explícito

- No se mueve entre tabs del mismo workspace por esta tecla: eso sigue en `m/M`
  (`0110`).
- No se mueve a un tab concreto del destino: va al tab activo de ese workspace.
- No se mueve una selección múltiple ni un panel que no esté enfocado.
- No se reordena dentro del tab destino: va al final.
- No se duplica una sesión.
- No se guarda el layout automáticamente; `s` sigue explícito.
- No se toca el daemon, el protocolo, los tokens, el picker, la ayuda, la copia,
  el historial ni el detalle.
- Sin modelo, hooks, configuración global ni dependencias.

## Tests

- `crates/harpe-tui/tests/tabs.rs` pasa de 10 a 12:
  1. `moving_the_focused_panel_to_the_next_workspace_keeps_the_target_layout_and_focus`:
     w1 tab1 `aaa,bbb`, w2 tab2 `ccc` con `even-vertical` y activo en w1; mover
     aaa → w1 tab1 `bbb` activo, w2 tab2 `ccc,aaa` con layout y foco intactos;
     `locate_session(aaa)` en w2/tab2.
  2. `moving_the_only_panel_removes_the_source_workspace_and_refuses_bad_targets`:
     w1 con un solo panel `aaa`, w2 `ccc`; mover → w1 desaparece, w2 activo
     `ccc,aaa`; un solo workspace rechaza `>`/`<`; un tab activo del destino con
     el `id` se rechaza sin cambios.
- `crates/harpe-tui/tests/tab_management.rs` pasa de 15 a 16 con
  `prefix_moves_the_focused_panel_to_next_and_previous_workspace`: `Prefijo+>`
  emite `MuxAction::MoveToNextWorkspace` y `<` `MoveToPrevWorkspace`, sin afectar
  `w/W`, `t/T`, `m/M`, `c/a/x`.
- `keys_cli` 3 con la aguja `</> mueve`; `help_overlay` 6 (cambia la línea, no la
  geometría).
- `picker_filter` 61, `delegated_panel` 5, `delegate` 24, `value` 7, `list` 5,
  `delegate_prune` 2, `delegate_list` 3 y lib de `harpe-tui` 45.
  `OK targets: 110`.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all` en verde.

## Verificación (Windows, 2026-12-02)

- w1/tab1 `AAA,BBB` (even-horizontal), w2/tab2 `CCC` (even-vertical) y foco AAA:
  `Ctrl+B >` → `movido a w2/tab2`; w1 activo (`ws 1/2`) con BBB; `Ctrl+B w` a w2
  → CCC (foco) y AAA al final con el layout del destino; `echo %H93%` en AAA
  imprime `persist` y `session.list` conserva los 3 ids: el PTY es el mismo tras
  mover.
- w1/tab1 `AAA` solo: `>` → `movido a w2/tab2`, w1 desaparece (`ws 1/1`), w2
  activo con CCC y AAA redimensionados (58x37). `<` en el primer workspace avisa
  `no hay workspace anterior`; con un solo workspace `>` avisa
  `no hay workspace siguiente`; no se mueve.
- w1/tab1 `AAA` y w2/tab2 `AAA`: `>` → `la sesión ya está en ese workspace`; sin
  duplicar.
- Con picker, ayuda, historial (lista y detalle) y copia abiertos, `>`/`<` no
  mueven.
- `s` y `y` → `layout guardado`; salir y `--restore-layout` restaura w2 activo
  (tab2, CCC y AAA, even-vertical) y w1/tab1 con BBB. Un movimiento posterior sin
  `s` no cambia el archivo.
- A 118 columnas los títulos salen completos y el tab bar `*1 tab2 … ws 2/2` no
  se pisa; a 80 el bar cabe en una línea y tras mover se ven CCC y AAA lado a
  lado (el tamaño del título se recorta en el borde, el daemon reporta 40x37).
  Sin solapes.
- **Observación:** en una de las pasadas, `harpe-client --lib` falló en
  `render::tests::el_overlay_de_ayuda_se_dibuja_y_se_quita_sin_cambiar_el_snapshot`
  (test de tiempo preexistente, 10 000 fps con `Instant`); pasó en la repetición
  y en 3 de 4 ejecuciones sueltas. No toca el diff de este slice.

## Consecuencias

- El movimiento de paneles queda completo: entre tabs con `m/M` y entre
  workspaces con `<`/`>`, sin perder sesión ni etiqueta.
- Un tab o workspace de un solo panel se convierte en «mover y retirar el
  origen», con el destino activo y el `attach_tab` normal; no quedan grupos
  vacíos.
- El layout guardado sigue explícito y compatible con `0048`.
- El daemon no se entera y no hay resize nuevo.
- Elegir un tab concreto del destino o crear un workspace desde el mux queda para
  `0113`/`0114` o para otra decisión.
- Queda anotado un test de render con timing frágil (no de este slice) como
  candidato a estabilizar.
