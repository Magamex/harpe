# 0093 — Selección manual de paths

Fecha: 2026-12-01
Estado: implementado; verificado y commiteado en `520a1a2`

## Contexto

Desde `0087`, el formulario de delegación del picker congelaba TODO el diff
contra `HEAD` más los no rastreados (sin `.harpe/`). El operador no podía dejar
fuera un archivo: la única vía era `harpe delegate --path` en la CLI, sin
formulario ni confirmación visual. `0087` excluyó la selección manual porque
tocaba el candidato congelado y la copia; esas piezas ya están hechas y
probadas, así que el hueco era sólo la lista y las teclas del formulario.

## Decisión

1. **La lista se toma al abrir el formulario.** `D` emite
   `PickerInput::BeginDelegate(command)`; el mux calcula `project_paths(repo)` y
   llama a `begin_delegate_form(command, paths)`. El picker sigue sin tocar git
   ni el sistema de archivos.
2. **Todas las rutas seleccionadas por defecto**
   (`PathChoice { path, selected: true }`); el default conserva el
   comportamiento actual. Repo limpio es lista vacía y plan exploratorio.
3. **`DelegateField::Paths` nuevo.** `Tab` recorre comando → motivo → tarea →
   rutas → comando; `BackTab` al revés. Se guarda `path_cursor`.
4. **Con `Paths` enfocado:** `j`/`k` o flechas mueven, `Espacio` marca o
   desmarca, `a` marca todas o ninguna (si ya están todas, quita), `Enter`
   planifica y `Esc` cierra; ningún carácter se escribe en los campos mientras
   el foco está en la lista, y `Tab`/`BackTab` siguen cambiando de campo.
5. **`DelegateFormRequest` gana `paths: Vec<String>`** y `delegate_request` usa
   esa lista en vez de `project_paths(repo)`. Plan, hash, confirmación y `apply`
   usan la selección; se mantiene el invariante de `0087` (lo mostrado,
   hasheado y copiado es lo mismo).
6. **Dibujo.** Con `Paths` enfocado se muestra la cabecera
   `rutas: N/M · espacio marca · a todas · Enter planifica` y una ventana de
   filas alrededor del cursor; cada fila muestra `[x]`/`[ ]` con la ruta
   relativa acotada por `flat_bounded`; el cursor se resalta y no hay cursor de
   texto. Sin foco se ve una línea `rutas: N/M · Tab para elegir`. El modal NO
   crece (`picker_rect` sigue en 14 de alto); la ventana usa el alto disponible
   y el pie queda visible.
7. **Cero marcadas es válido:** plan `0 archivos · 0 B` y `y` crea un worktree
   sin candidato.
8. **La lista es una foto de paths, no de contenido.** Si un marcado desaparece
   antes de `Enter`, `plan` falla con el error acotado de siempre; un archivo
   nuevo después de `D` no aparece hasta reabrir.
9. **Sin tope artificial de paths** (sólo la ventana visible), sin selección por
   patrón o carpeta, sin reordenar (orden de `project_paths`), sin persistir la
   selección, sin portapapeles, sin detalle por archivo en la confirmación
   (sigue el resumen de archivos y bytes), sin tocar el handoff ni el default de
   la CLI (`0090`).

## Alcance explícito

- No cambia el default de la CLI (`0090`): sigue congelando todo salvo
  `--no-candidate`.
- No hay selección por patrón, extensión ni carpeta: es archivo por archivo.
- No se puede añadir una ruta que no esté en el diff o en los untracked; para
  eso sigue `--path`.
- No se reordena la lista y no se guarda la selección en el layout ni en
  archivos.
- Sin daemon, protocolo, modelo, hooks ni configuración global.

## Tests

- `crates/harpe-tui/tests/picker_filter.rs` pasa de 46 a 48 con
  `the_path_field_starts_with_every_candidate_and_only_selected_paths_plan`
  (tres marcadas al abrir, `Tab` a Paths, `j`, Espacio, `a`, BackTab y `Enter`
  con exactamente las marcadas) y
  `the_path_window_follows_the_cursor_and_the_title_names_it` (12 rutas,
  ventana con cursor, título `Delegar · rutas` y ruta larga con `…`). También se
  adaptaron los tests de `D` y `begin_delegate_form`.
- Test unitario en `mux_run.rs`: `delegate_request` usa `form.paths` y no
  `project_paths(repo)`.
- `delegation_handoff` sigue en 4; `keys_cli` 3. Sin archivos nuevos:
  `OK targets: 109`.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all` en verde.

## Verificación (Windows, 2026-12-01)

- PTY real con `README.md` modificado, `docs/otro.md` modificado, `src/nuevo.txt`
  no rastreado y `.harpe/delegations.jsonl`: `D` y `Tab` tres veces → título
  `Delegar · rutas`, `rutas: 3/3`, tres filas `[x]` y `.harpe/` ausente.
- `j` y `Espacio` sobre la segunda → `2/3`; `Enter` → `2 archivos · 41 B`, hash
  `d0ccf104…` idéntico al de
  `harpe delegate plan --path README.md --path src/nuevo.txt`; `y` → el worktree
  trae esos dos y `docs/otro.md` queda en su versión de `HEAD` (no se copia la
  modificación).
- `a` → `0/3`, `Enter` → `0 archivos · 0 B` (hash `e3b0c442…`); `n` vuelve y
  `a` restaura `3/3`.
- Repo de 22 rutas: la ventana muestra 8 filas y `j` la desplaza con el cursor
  visible; una ruta larga termina en `…`; a 80 columnas la cabecera y el pie
  siguen visibles, sin filas pisadas.
- Borrar un archivo marcado con el formulario abierto: `Enter` avisa, no crea
  worktree y el formulario sigue; al reabrir `D` la lista ya no lo incluye.
- Regresión: `v` sigue abriendo `Delegar · handoff`; sin foco se ve
  `rutas: N/M · Tab para elegir`; `Esc` cierra.
- Observaciones menores: el aviso de error del plan queda recortado por una
  barra de 10 columnas (`delegar: …`); `rutas: N/M` cuenta seleccionadas sobre
  total y el cursor sólo se distingue por color.

## Consecuencias

- El picker alcanza a la CLI: se delega un subconjunto sin salir del mux, y lo
  marcado es exactamente lo que se hashea, confirma y copia.
- El default no cambia (todo marcado); desmarcar es deliberado y visible en el
  resumen de archivos y bytes.
- Un diff enorme no agranda el modal; sólo crece el vector y la ventana se
  desplaza.
- La selección manual no reemplaza `--path` ni el default de la CLI; ambos
  caminos siguen disponibles.
- Seleccionar por carpeta o patrón, o recordar la última selección, sería otra
  decisión; aquí se marca archivo por archivo y no se persiste nada.
