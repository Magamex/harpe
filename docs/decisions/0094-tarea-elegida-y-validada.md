# 0094 — Tarea elegida y validada

Fecha: 2026-12-01
Estado: implementado; verificado y commiteado en `4d11866`

## Contexto

`0017` y `0027` fijan que una delegación con tarea apunta a su documento
Markdown en `.harpe/tasks`, sin parafrasearlo. El formulario pedía el id como
texto libre y el motor sólo lo usaba si el archivo existía: `select_reason`
dejaba `task_file = None` y `render_prompt_with_paths` omitía la línea del
documento. Con `--reason` explícito (el caso normal del formulario) no había
error ni aviso: el plan mostraba la tarea, el handoff viajaba sin el documento y
el agente delegado nunca lo leía. `0093` ya tenía el patrón de lista (foto al
abrir, ventana y teclas sin escritura) para las rutas.

## Decisión

1. **La tarea se elige de una lista real.** `D` abre el formulario con
   `project_paths(repo)` y `TaskStore::new(repo/.harpe/tasks).list()`; cada
   opción es `TaskChoice { id, title }`; la fila 0 es siempre `sin tarea` y es
   el default. El picker no lee archivos: recibe la lista.
2. **`DelegateField::Task` deja de ser texto y pasa a lista.** `Tab` recorre
   comando → motivo → tarea → rutas → comando; `BackTab` al revés. Con la tarea
   enfocada, `j`/`k` o flechas mueven, `Enter` planifica, `Tab`/`BackTab`
   recorren y `Esc` cierra; ningún carácter se escribe. `sin tarea` deja el id
   vacío.
3. **Dibujo en ventana, como las rutas.** Con foco, la cabecera es
   `tareas: N · j/k elige · Enter planifica` y una ventana alrededor del cursor;
   cada fila muestra `> ` más id y título acotado con `flat_bounded`. Sin foco
   se ve `tarea: <id> · <título>` o `tarea: sin tarea`. Si `.harpe/tasks` no
   existe o está vacío, sólo queda `sin tarea` y el plan sigue válido. El modal
   no crece (14 de alto) y el pie sigue visible.
4. **Un store ilegible no impide delegar.** El formulario abre con `sin tarea` y
   el mux deja un aviso acotado `tareas: <motivo>`; no se inventan ids ni se
   muestran documentos a medias.
5. **El motor valida.** En `harpe_delegate::plan`, si `input.task` es `Some` y
   `task_file` es `None`, falla con `la tarea <id> no existe en <dir>/tasks`.
   Cubre `plan`, `prompt`, `check` y `apply` desde la CLI, y mantiene la garantía
   aunque un cliente mande un id inventado. Sin tarea no hay error.
6. **El resto no cambia.** `DelegateFormRequest.task` sigue siendo el id
   elegido; hash, confirmación, `apply` y handoff no cambian. Sin daemon,
   protocolo, modelo, hooks ni configuración global.

## Alcance explícito

- No se crean ni editan tareas desde el formulario: sigue `harpe tasks add`.
- No se elige por título ni búsqueda: se recorre la lista ordenada como
  `harpe tasks list`.
- No se muestran cuerpo, especificación, avance ni pendiente; sólo id y título
  acotado.
- No cambia el formato del handoff; sigue apuntando a la ruta absoluta del
  documento.
- No se toca `plan` sin `--task`; no se recuerda la última tarea; no se persiste
  nada.

## Tests

- `crates/harpe-delegate/tests/delegate.rs` pasa de 18 a 19 con
  `a_task_that_does_not_exist_is_refused`: un id falso nombra la tarea y el
  directorio y no escribe; con una tarea real, `task_file` es `Some` y el prompt
  lleva `Documento de la tarea: <ruta absoluta>` sin parafrasear.
- `crates/harpe-tui/tests/picker_filter.rs` pasa de 48 a 50 con
  `the_task_field_starts_at_none_and_plans_the_selected_id` (default
  `sin tarea`, Tab, `j`, Enter con ese id y fila 0 que emite vacío) y
  `the_task_window_follows_the_cursor_and_bounds_titles` (13 filas con
  `sin tarea`, ventana con cursor, título largo con `…` y cabecera con el
  total). Se ajustaron los tests que usaban texto libre para el campo tarea.
- Test unitario en `mux_run.rs`: el formulario recibe la lista del store y un
  store ilegible deja `sin tarea` más el aviso.
- `delegation_handoff` 4; `keys_cli` 3; la lib de `harpe-tui` pasa de 33 a 34.
  Sin archivos nuevos: `OK targets: 109`.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all` en verde.

## Verificación (Windows, 2026-12-01)

- PTY real con dos tareas creadas con `harpe tasks`: `D` y `Tab` dos veces →
  `tareas: 3 · j/k elige · Enter planifica`, filas `sin tarea`, la más nueva y
  la anterior, título largo con `…`; rutas `1/1` sin `.harpe/`.
- `j` a la tarea nueva y `Enter` → plan con `tarea: <id>`; `v` muestra
  `Documento de la tarea: <ruta absoluta> — léelo completo, no un resumen.` sin
  resumir el documento.
- `k` a `sin tarea` → plan sin la línea del documento; `y` crea el worktree.
- `harpe delegate plan --task no-existe --reason explorar` →
  `Error: la tarea no-existe no existe en .harpe\tasks` (exit 1, sin worktree ni
  escritura); con una tarea real, `task_file` correcto.
- `.harpe/tasks` vacío → sólo `sin tarea`. Documento corrupto → el store falla,
  el formulario abre con `sin tarea` y aviso, y el plan no se bloquea.
- 10 tareas → `tareas: 11` (cuenta `sin tarea`), ventana de 9 filas que sigue al
  cursor, títulos con `…` y pie intacto a 80 columnas.
- Regresión: escribir con la tarea enfocada no llega a comando ni motivo; `v`
  abre el handoff; `b` retira; `Esc` cierra.
- Observaciones menores: el aviso `tareas: …` se recorta en barras de 10
  columnas; el prefijo `> ` es decorativo (el cursor sólo se distingue por
  color); el error muestra el `--dir` tal como se pasó.

## Consecuencias

- El handoff de una tarea elegida siempre apunta a un documento existente; el id
  se elige, no se teclea.
- Un `--task` equivocado deja de degradar el handoff en silencio: falla antes de
  crear nada.
- El formulario mantiene su tamaño con el patrón de ventana.
- Un almacén roto no bloquea delegar por motivo; se avisa y se sigue con
  `sin tarea`.
- La lista es una foto al abrir: una tarea creada después no aparece hasta
  reabrir.
- Buscar o crear tareas desde el formulario sería otra decisión.
