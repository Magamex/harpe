# 0110 — Mover el panel enfocado entre tabs

Fecha: 2026-12-02
Estado: implementado; verificado y commiteado en `1e237c9`

## Contexto

El mux agrupa sesiones en tabs y workspaces, pero sólo sabía agregar (`Prefijo+a`
desde el picker), crear (`c`) y cerrar (`x`) tabs. Para reorganizar un panel
existente había que cerrar la sesión y volver a abrirla, perdiendo el
`PaneMeta`, el foco y el layout del tab destino. `Workspaces` ya tenía las piezas
puras (`locate_session`, `focus_session`, `add_ids_to_active_tab`,
`close_active_tab`, `prune_empty`) y el daemon no sabe nada de tabs: mover un
panel es una operación de cliente.

El prefijo tenía `m`/`M` libres; `t`/`T` cambia de tab y `w`/`W` de workspace.

## Decisión

1. **Teclas:** `Prefijo + m` mueve el panel enfocado al tab siguiente;
   `Prefijo + M` al anterior. Sin ciclo: en el último tab `m` avisa
   `no hay tab siguiente`; en el primero, `M` avisa `no hay tab anterior`; un
   solo tab no mueve. Sólo sin picker, ayuda, copia o historial.
2. **Se mueve el panel enfocado del tab activo dentro del workspace:** se quita
   su `PaneMeta` del origen y se agrega al final del destino. `id`, etiqueta y
   sesión no cambian; el destino conserva su layout, su orden y su foco (el
   movido no roba foco). No se mueve entre workspaces.
3. **Origen con más paneles:** el origen sigue activo; su foco cae al vecino como
   al cerrar un panel; sus paneles se readjuntan y redimensionan con
   `reattach_active`. El movido queda en el destino inactivo: se desadjunta y
   conserva su tamaño hasta que ese tab se active.
4. **Origen con un solo panel:** el tab origen se retira (no queda un tab vacío),
   el destino pasa a activo y el movido se adjunta con `attach_tab`. Si el origen
   era el único tab del workspace, `prune_empty` retira el workspace; el destino
   sigue. El árbol mantiene su invariante de al menos un tab y un panel.
5. **Destino inválido o duplicado:** si el tab destino ya contiene esa sesión, no
   se mueve (`la sesión ya está en ese tab`); si no existe, se avisa y no se toca
   nada. El destino nunca es el activo salvo cuando el origen se retira; entonces
   el foco es el que el destino ya tenía.
6. **Aviso y layout:** sin confirmación, como `a`;
   toast `movido a <nombre del tab>` o el error, y el historial de `0108` lo
   registra. El layout guardado no
   se actualiza solo: `s` sigue siendo la escritura explícita y `--restore-layout`
   restaura lo guardado.
7. **Sin daemon ni resize delicado:** no hay llamadas nuevas; `session.list`,
   tokens y paneles no cambian. El único resize es el readjuntado o activado
   existente.

## Alcance explícito

- No se mueve un panel entre workspaces; sólo entre tabs del workspace activo.
- No se mueve un panel que no esté enfocado, ni una selección múltiple.
- No se reordena dentro del mismo tab: el movido va al final del destino.
- No se cambia el nombre del tab, su layout ni su foco destino.
- No se duplica una sesión.
- No se guarda el layout automáticamente.
- No se toca el daemon, el protocolo, los tokens, el picker, la ayuda, la copia
  ni el historial.
- Sin modelo, hooks, configuración global ni dependencias.

## Tests

- `crates/harpe-tui/tests/tabs.rs` pasa de 8 a 10:
  1. `moving_the_focused_panel_keeps_the_target_layout_and_focus`: tab1
     `aaa,bbb`, tab2 `ccc` con `even-vertical` y foco en `aaa`; mover aaa → tab1
     `bbb` activo, tab2 `ccc,aaa` con layout y foco intactos, `locate_session(aaa)`
     en tab2.
  2. `moving_the_only_panel_removes_the_source_tab_and_refuses_bad_targets`:
     tab1 `aaa`, tab2 `ccc`; mover aaa → tab1 desaparece, tab2 `ccc,aaa` activo;
     un solo tab rechaza `m`/`M`; un destino que ya tiene el `id` se rechaza sin
     cambios.
- `crates/harpe-tui/tests/tab_management.rs` pasa de 14 a 15 con
  `prefix_moves_the_focused_panel_to_next_and_previous_tab`: `Prefijo+m` emite
  `MuxAction::MoveToNextTab` y `Prefijo+M` `MoveToPrevTab`, sin afectar `t/T`,
  `w/W`, `c/a/x`.
- `keys_cli` 3 con la aguja `m/M mueve`; `help_overlay` 6 (cambia la línea, no la
  geometría).
- `picker_filter` 61, `delegated_panel` 5, `delegate` 24, `value` 7, `list` 5,
  `delegate_prune` 2, `delegate_list` 3 y lib de `harpe-tui` 44.
  `OK targets: 110`.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all` en verde.

## Verificación (Windows, 2026-12-02)

- tab1 `AAA,BBB` (even-horizontal, foco AAA) y tab2 `CCC` (even-vertical):
  `Ctrl+B m` → `movido a tab2`; tab1 activo con BBB; `t` → tab2 con CCC y AAA
  (even-vertical, movido al final, foco en CCC); `T` → tab1 sólo BBB.
  `session.list` conserva los 3 ids y `echo %H91%` en AAA imprime `persist`:
  el PTY es el mismo tras mover.
- tab1 con un solo panel: `m` → tab1 desaparece, tab2 activo con CCC y AAA
  redimensionados (even-horizontal, 58x37). `M` desde el primer tab avisa
  `no hay tab anterior`; un solo tab avisa `no hay tab siguiente`; no se mueve.
- `--tab tab1:AAA --tab tab2:AAA`: `m` → `la sesión ya está en ese tab`, sin
  duplicar.
- Con el picker abierto `Ctrl+B m` no mueve; con la ayuda, la tecla la cierra
  (comportamiento previo) y no mueve; con historial y copia, se ignora. El tab
  bar no cambia.
- `s` y `y` → `layout guardado`; salir y `--restore-layout` restaura tab1 (BBB)
  y tab2 (CCC, AAA, even-vertical). Un movimiento posterior sin `s` no cambia el
  archivo.
- A 118 y 80 columnas el tab bar cabe en una línea
  (`*1 tab1  2 tab2  [+] nuevo [x] cerrar ws 1/1`), los paneles tienen título y
  borde sin solapes (a 80 los títulos se recortan, no se pisan) y el movido se ve
  al activar el destino.
- La rama `no hay otro tab` es inalcanzable con un solo tab; el aviso que se ve
  es `no hay tab siguiente/anterior`, que es el pedido.

## Consecuencias

- Reorganizar tabs deja de exigir cerrar y reabrir: el panel conserva su sesión,
  su etiqueta y el layout del destino.
- El daemon no se entera; el movimiento es puro cliente y reversible con otro
  `m`/`M` mientras el tab origen exista.
- Un tab de un solo panel se convierte en «mover y retirar el origen», con el
  destino activo y el `attach_tab` normal; no queda un tab vacío.
- El layout guardado sigue siendo explícito: `s` es la única escritura, como en
  `0048`.
- Mover entre workspaces queda fuera; sería otra decisión con su propio par de
  teclas.
