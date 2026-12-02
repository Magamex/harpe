# 0114 — Renombrar tab y workspace

Fecha: 2026-12-02
Estado: implementado; verificado y commiteado en `bd93407`

## Contexto

El mux agrupa sesiones en tabs y workspaces, pero sus etiquetas son las del
arranque (`tabN`, `workspaceN`) o las de `--tab`. `0110`–`0113` permiten mover
paneles y reordenar tabs, así que el árbol ya se organiza; faltaba ponerle
nombres legibles. El nombre vive en `Tab.name` y `Workspace.name`;
`layout_store` ya los serializa como `name` en `harpe-mux-layout/v1` y el topbar
los dibuja.

Las teclas del prefijo `n/p`, `t/T`, `w/W`, `m/M`, `<`/`>`, `,`/`.` y `c/a/x` ya
estaban tomadas; `r`/`R` estaban libres (la `r` de refrescar es del picker, otra
capa).

## Decisión

1. **Teclas y alcance:** `Prefijo + r` renombra el tab activo; `Prefijo + R` el
   workspace activo. Sólo sin picker, ayuda, copia, historial ni detalle. No se
   renombra un tab oculto ni un workspace que no sea el activo.
2. **Overlay de texto:** modal `Renombrar tab` o `Renombrar workspace` con el
   nombre actual precargado y el cursor al final; imprimibles hasta 24,
   `Backspace` borra, `Enter` guarda y `Esc` vuelve. Los controles se ignoran al
   teclear; el nombre se recorta de espacios al guardar.
3. **Validación:** vacío o sólo espacios se rechaza con
   `el nombre no puede estar vacío`; no hay «volver al automático» borrando (se
   escribe `tabN` o `workspaceN`). También se rechazan un nombre ya usado por otro
   tab del mismo workspace (`ya hay un tab con ese nombre`), uno ya usado por otro
   workspace (`ya hay un workspace con ese nombre`) y un texto que dispare el
   heurístico de secretos de `harpe_memory` (`el nombre parece un secreto`). El
   error se muestra dentro del overlay y el nombre anterior no cambia.
4. **El nombre manual reemplaza `Tab.name`/`Workspace.name`** y gana hasta el
   próximo renombrado; no hay bandera de automático. El topbar, `w/W`, `t/T`, los
   toasts y el historial usan el nombre nuevo; las sesiones, el layout y el foco
   no cambian.
5. **Persistencia:** `s` sigue siendo la única escritura (guarda orden, nombres y
   layout); `--restore-layout` los restaura. El esquema de `0048` no cambia:
   `WorkspaceLayout.name` y `TabLayout.name` ya existen.
6. **Aviso:** al guardar, `tab renombrado a <nombre>` o
   `workspace renombrado a <nombre>`; el historial de `0108` lo registra. `Enter`
   guarda y es reversible renombrando otra vez.
7. **Sin más alcance:** no se renombra desde la CLI ni el picker, no se cambia el
   orden ni el foco, no se crean workspaces y no se toca el daemon, los tokens, el
   protocolo, el modelo, los hooks ni la configuración global.

## Alcance explícito

- Sólo el tab activo o el workspace activo, nunca ambos ni uno oculto.
- El nombre es una etiqueta del cliente: no viaja al daemon ni a `session.list`.
- Vacío, duplicado o con secreto se rechaza; el anterior queda intacto.
- No se admiten caracteres de control; el overlay los ignora.
- No se guarda automáticamente; `s` es explícito y el archivo de `0048` conserva
  su esquema.
- Sin historial de nombres ni «deshacer»; volver al anterior es otro renombrado.
- Sin daemon, protocolo, modelo, hooks ni configuración global.

## Tests

- `crates/harpe-tui/tests/tabs.rs` pasa de 14 a 16:
  1. `renaming_the_active_tab_changes_its_label_and_keeps_state`: renombrar a
     `api` conserva layout `MainHorizontal`, foco 1 y paneles; el otro tab sigue
     `tab2`; `layout_store::capture` devuelve `api` sin escribir.
  2. `renaming_rejects_empty_duplicates_and_keeps_the_old_name`: vacío o espacios,
     duplicado `otro`, secreto y control se rechazan y el anterior sigue; el
     workspace pasa a `backend` y deja `workspace2`.
- `crates/harpe-tui/src/rename.rs` NUEVO (módulo de la lib, sin target) con 2
  contratos: el formulario precarga, escribe hasta 24, ignora controles y borra
  con `Backspace`; `validate` rechaza vacío tras recortar y un secreto, y acepta
  un nombre normal. La lib de `harpe-tui` pasa de 45 a 47.
- `tab_management.rs` pasa de 17 a 18 con `prefix_opens_rename_for_tab_and_workspace`:
  `Prefijo+r` emite `MuxAction::RenameTab` y `Prefijo+R` `RenameWorkspace`, sin
  afectar `n/p`, `t/T`, `w/W`, `m/M`, `<`/`>`, `,`/`.` ni `c/a/x`.
- `keys_cli` 3 con la aguja `r/R renombra`; `help_overlay` 6 (cambia la línea, no
  la geometría).
- `picker_filter` 61, `delegated_panel` 5, `delegate` 24, `value` 7, `list` 5,
  `delegate_prune` 2 y `delegate_list` 3. `OK targets: 110`.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all` en verde.

## Verificación (Windows, 2026-12-02)

- workspace1 con `tab1`, `tab2` y `otro`, workspace2 con `tab3` y `tab2` activo:
  `Ctrl+B r` → overlay `Renombrar tab` con `tab2`; escribir `api`; `Enter` →
  toast `tab renombrado a api` y bar `1 tab1 *2 api 3 otro`; `t/T`, `m/M` y
  `,/.` siguen funcionando; el historial lo registra.
- `Ctrl+B R` → `Renombrar workspace` con `workspace1`; `backend`; `Enter` → toast
  y el hueco del topbar pasa de `ws 1/2` a `ws backend`; `w` a workspace2 sigue
  `ws 2/2`; `s` y `--restore-layout` conservan `backend`.
- Validaciones sin cambiar el anterior: vacío → `el nombre no puede estar vacío`;
  `tab1` → `ya hay un tab con ese nombre`; `workspace2` →
  `ya hay un workspace con ese nombre`; `API_KEY=abc123` →
  `el nombre parece un secreto` (sin eco). `Esc` no cambia nada.
- Con picker, ayuda, historial (lista y detalle) o copia abiertos, `r`/`R` no
  abren el overlay; dentro del overlay, `r`, `R`, `q` y el prefijo son texto.
- `s` y `y` → `layout guardado`; `mux-layout.json` contiene `backend` y `otro`;
  `--restore-layout` restaura nombres y orden. Sin `s`, renombrar `otro` a
  `prueba` no toca el JSON y al restaurar vuelve `otro`.
- A 118 y 80 columnas el overlay muestra 24 caracteres con cursor y el hueco se
  recorta (`ws backend`, `ws abcdef…`) sin mover `[+] nuevo` ni `[x] cerrar`.

## Límite

- El hueco del workspace es fijo (10 celdas): un nombre largo se recorta con
  `…`. No se ensanchó `TOPBAR_RIGHT_WIDTH` para no quitarle espacio a los tabs ni
  cambiar la geometría de los botones.
- Los nombres automáticos `workspace<N>` muestran `ws i/n`; en cuanto se renombra,
  el hueco muestra el nombre.

## Consecuencias

- Los tabs y workspaces dejan de llamarse `tabN`/`workspaceN`: el operador les
  pone nombres legibles sin cerrar sesiones ni reiniciar.
- El nombre manual gana hasta el próximo renombrado; no hay bandera de automático
  y el vacío no lo restaura.
- `0048` no cambia de esquema; `s` persiste y el restore recupera.
- El renombrado es cliente puro y no toca sesiones, tokens, foco ni layout: sólo
  la etiqueta, el bar y el hueco del workspace.
- Un nombre duplicado o con secreto se rechaza en el overlay; no quedan etiquetas
  ambiguas ni un secreto guardado en el layout.
