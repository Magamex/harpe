# 0116 — Workspace nuevo con el panel enfocado

Fecha: 2026-12-02
Estado: implementado; verificado y commiteado en `e6380b4`

## Contexto

El mux podía crear tabs en el workspace activo (`c`), mover paneles entre tabs
(`m/M`, `0110`) y entre workspaces (`<`/`>`, `0112`), reordenar (`0113`) y
renombrar (`0114`). Pero no podía crear un workspace: sólo existían los de
`--tab` o los restaurados del layout. `w/W` cambia entre los existentes.

Un workspace vacío no encaja en el árbol: `Workspaces` garantiza al menos un tab
y un panel por tab, y `prune_empty` retira los grupos sin paneles. El mínimo que
sí encaja es mover el panel enfocado a un workspace nuevo con un único tab que lo
contenga y activarlo; el origen se poda como en `0112`. `W` ya era «workspace
anterior»; `N` estaba libre.

## Decisión

1. **Tecla:** `Prefijo + N` crea un workspace nuevo con el panel enfocado y lo
   activa. Sólo sin picker, ayuda, copia, historial, detalle ni renombrado. Sin
   confirmación: el movimiento es reversible.
2. **Qué se mueve:** el `PaneMeta` enfocado sale del tab activo del origen (con el
   ajuste de foco que ya usan `0110`/`0112`) y entra en un tab nuevo del
   workspace nuevo. `id`, etiqueta y sesión no cambian. El tab nuevo conserva el
   layout del tab origen y su foco es el panel movido.
3. **Nombre generado `workspaceN`** (único, como `add_tab`) y tab `tab1`; se puede
   renombrar con `r/R`. Toast `workspace nuevo: <nombre>`.
4. **Origen:** si el tab queda con más paneles, el workspace origen sigue
   (inactivo) con su foco ajustado; si el tab queda vacío se poda; si el workspace
   queda sin tabs, `prune_empty`. El nuevo workspace queda activo en todos los
   casos.
5. **Sin duplicados posibles:** el panel sale de su tab. Un solo panel funciona:
   el nuevo workspace lo tiene y el origen se poda; no se permite un workspace sin
   paneles.
6. **`s` sigue siendo la única escritura;** `--restore-layout` restaura. El
   esquema `harpe-mux-layout/v1` no cambia.
7. **Sin daemon:** el resize es `reattach_active`/`attach_tab` al cambiar de
   workspace activo.

## Alcance explícito

- No se crea un workspace vacío ni un tab sin sesiones.
- No se crea desde el picker ni se elige nombre al crear; el generado se cambia
  con `r/R`.
- No se mueve una selección múltiple ni un panel no enfocado.
- No se cambia el workspace activo por otro que no sea el nuevo.
- No se toca el tab origen más allá de quitar el panel y podar lo que quede
  vacío.
- No se guarda el layout automáticamente.
- Sin daemon, protocolo, modelo, hooks ni configuración global.

## Tests

- `crates/harpe-tui/tests/tabs.rs` pasa de 16 a 18:
  1. `a_new_workspace_takes_the_focused_panel_and_keeps_the_source`:
     workspace1 y workspace2, con dos paneles en el activo, foco en `bbb` y
     `EvenVertical`; `N` crea `workspace3`/`tab1` con `bbb`, layout y foco 0,
     activo; el origen conserva `aaa` y su workspace; `locate_session` reparte
     bien.
  2. `a_new_workspace_from_the_only_panel_prunes_the_source`: un solo panel; el
     origen desaparece, queda `workspace2` activo con `aaa`, y
     `layout_store::capture` lo incluye con su layout; no hay workspace vacío.
- `tab_management.rs` pasa de 18 a 19 con
  `prefix_creates_a_workspace_with_the_focused_panel`: `Prefijo+N` emite
  `MuxAction::NewWorkspaceWithPanel`, sin afectar `n/p`, `w/W`, `m/M`, `<`/`>`,
  `,/.`, `r/R` ni `c/a/x`.
- `keys_cli` 3 con la aguja `N nuevo`; `help_overlay` 6 (cambia la línea
  `w/W … · N nuevo`).
- `picker_filter` 61, `delegated_panel` 5, `delegate` 24, `value` 7, `list` 5,
  `delegate_prune` 2, `delegate_list` 3, lib de `harpe-tui` 47 y
  `harpe-client` render 26. `OK targets: 110`.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all` en verde.

## Verificación (Windows, 2026-12-02)

- workspace1/tab1 con AAA y BBB (foco AAA): `Ctrl+B N` →
  `workspace nuevo: workspace2`, topbar `ws 2/2`, activo el workspace nuevo con
  `tab1` y AAA, layout even-horizontal y foco AAA; `W` a `ws 1/2` (BBB) y `w` a
  `ws 2/2` (AAA).
  `session.list` conserva los 3 ids y `echo %H97%` en AAA imprime `persist`: el
  PTY es el mismo tras mover.
- Con un workspace de un solo panel (`backend`/`api` con AAA), `N` poda el
  origen: quedan `workspace1` (BBB) y `workspace3` (el nuevo, `ws 2/2`) activo
  con AAA; `s` y `--restore-layout` lo recuperan.
- Sobre el workspace y el tab nuevos: `Ctrl+B R` →
  `workspace renombrado a backend` (topbar `ws backend`) y `Ctrl+B r` →
  `tab renombrado a api` (bar `*1 api`); `s` lo guarda.
- Con picker, ayuda, historial, copia o renombrado abiertos, `N` no crea; en el
  overlay de renombrado `N` es texto. En el picker, `N` abre su formulario de
  sesión nueva (tecla preexistente), no un workspace.
- A 118 y 80 columnas el bar (`*1 tab1 … ws 2/2`) y los paneles no se pisan; el
  movido se ve con su layout (78x37 y 118x37).
- `--plain` conserva la creación y el toast.

## Consecuencias

- El mux puede crear workspaces desde la interfaz sin un workspace vacío: el
  panel enfocado es el contenido inicial y el origen se poda si queda vacío.
- El workspace nace con nombre generado y se renombra con `0114`; `s` lo persiste
  sin cambiar el esquema de `0048`.
- El panel conserva sesión, etiqueta y layout del tab origen; el workspace nuevo
  se activa y el panel se adjunta con el resize existente.
- `W` sigue siendo «workspace anterior»; `N` no choca con el foco, el movimiento,
  el reordenamiento ni la creación de tabs.
- Un workspace vacío sigue sin existir por diseño.
