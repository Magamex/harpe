# 0125 — Diff del panel en el mux

Fecha: 2026-12-02
Estado: implementado; verificado y commiteado en `0cc9542`

## Contexto

El mux ya muestra paneles, estados y delegaciones, pero para revisar qué cambió
un agente había que salir a otra terminal y ejecutar `git diff` a mano. La
revisión de diffs es una de las razones del proyecto y el panel delegado ya
conoce su worktree aislado; faltaba una vista de sólo lectura dentro del mux.

La pieza debía convivir con el resto de overlays, no escribir el índice y
degradar con un mensaje cuando el directorio no es un repo o no hay git, en vez
de romper el mux.

## Decisión

1. **Entrada:** `Prefijo+G` abre un overlay de sólo lectura con el diff del panel
   enfocado. Sólo si no hay picker, ayuda, copia, historial, búsqueda o diff
   abiertos. Es la única tecla y el único comando nuevos.
2. **Directorio:** un panel delegado con `info.worktree` usa ese worktree; un
   panel humano usa `mux_cwd` y el título lo delata. El daemon no publica `cwd`,
   así que no se puede usar el `--cwd` de la sesión. Sin directorio conocido, el
   aviso es `diff: no sé el directorio del panel` y el overlay no abre.
3. **Git de lectura:** `git status --porcelain=v1 --untracked-files=all` y
   `git diff HEAD --no-color --no-ext-diff --no-textconv -M`, con
   `core.quotepath=false`; si no hay `HEAD`, cae a `git diff`. No escribe el
   índice ni archivos. Sin repo o sin git, la vista degrada a
   `no es un repositorio git`.
4. **Modelo puro:** `diff.rs` expone `DiffView { dir, files, notes, truncated }`,
   `DiffFile { path, status, added, removed, lines }`,
   `Status { Modified, Added, Deleted, Renamed, Binary }` y
   `DiffLine { Meta, Hunk, Add, Del, Context }`. `collect(dir)` nunca falla y
   `parse_patch(text)` no invoca git.
5. **No rastreados y binarios:** un archivo nuevo se marca `Added` con preview
   (120 líneas o 16 KB por archivo, máximo 25 archivos); un NUL en los primeros
   4 KB lo marca `Binary` sin contenido, igual que `Binary files … differ` en un
   binario rastreado.
6. **Topes:** el parche se corta a 6.000 líneas o 512 KB con `truncated` y la
   nota `recortado: N líneas`; cada archivo se corta a 1.500 líneas con
   `… archivo recortado`. Las líneas largas se recortan; no hay scroll
   horizontal.
7. **Render:** título `diff: <ruta>` con la ruta recortada por la cola y `.` de
   marca (reusa `clip_tail` de `0093`); resumen `N archivos · +A −R` con una nota
   cuando hay archivos, sin repetir la ruta; lista de archivos con `▸` en el
   actual, `path +A −M` y marcas `nuevo/borrado/renombrado/binario`, máximo 6
   filas con ventana que sigue al seleccionado; si la altura es muy chica, una
   cabecera única. El cuerpo colorea `+` verde, `-` rojo, `@@` cian, meta gris y
   binario magenta, con la línea actual en REVERSED. Pie:
   `archivo i/N · línea j/M · j/k n/p g/G r y · Esc`.
8. **Teclas:** `j`/`k` o flechas, `PgUp`/`PgDn`, `g`/`G`, `n`/`p` para archivo,
   `r` refresca, `y` copia la ruta y `Esc`/`q` cierra.

## Alcance explícito

- Sólo lectura: no escribe índice, archivos ni estado de git.
- Sin scroll horizontal, sin vista side-by-side, sin numeración del archivo
  original y sin anotaciones; esas piezas quedan para `0126`/`0127`.
- El diff de un panel humano usa el cwd del mux, no el `--cwd` de la sesión,
  porque `session.list` no publica `cwd`. El título lo delata.
- Sin `--json` nuevo, sin daemon, protocolo ni modelo; sin dependencias nuevas.
- Un panel sin directorio o fuera de un repo no rompe: avisa y se cierra con
  `Esc`.

## Tests

- Unitarios de `diff`: 4/4. Dos archivos y conteos sin confundir `+++` y `---`,
  binario, rename y un parche de 7.000 líneas que queda en 6.000.
- `crates/harpe-tui/tests/diff_view.rs` NUEVO, 7/7: modificado, nuevo con
  preview, binario rastreado, borrado, no-repo, 3.000 líneas cortadas a 1.500 y
  sólo lectura con índice y `status` idénticos antes y después.
- `keys_cli` 3/3 con `G diff`; `harpe keys --view mux` y la ayuda del mux lo
  incluyen.
- `verify-all` pasa de 115 a 116 targets y queda en verde.

## Verificación (Windows, 2026-12-02)

- PTY real a 80 y 118 columnas: resumen, lista y pie se leen; el panel delegado
  muestra SU worktree; `n`/`p` mueven el `▸`; `largo.txt` de 3.000 líneas corta
  con el marcador y el mux sigue respondiendo; sin git no hay pánico.
- El índice y `git status` quedan idénticos antes y después de abrir y cerrar la
  vista.
- Sin repositorio, el resumen es `0 archivos · +0 −0`, el cuerpo muestra una sola
  vez `no es un repositorio git` y `Esc` cierra.
- `verify-all` 116/116; `fmt`, `clippy -D warnings` y `build --release` en verde.

## Consecuencias

- Revisar el trabajo de un panel deja de exigir otra terminal: el diff se abre
  desde el mux y respeta el worktree aislado del delegado.
- La vista es puramente de lectura y acotada: un repo enorme no cuelga el mux ni
  inunda la memoria.
- `collect` y `parse_patch` quedan como base para comparar paneles (`0126`) y
  anotar el diff (`0127`).
- La limitación del cwd humano es explícita y visible en el título; resolverla
  exigiría que el daemon publique `cwd`.
- El estado de git no se toca, así que abrir el diff no interfiere con el agente
  ni con un `apply` en curso.
