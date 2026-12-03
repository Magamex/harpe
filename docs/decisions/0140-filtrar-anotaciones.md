# 0140 — Filtrar anotaciones

Fecha: 2026-12-03
Estado: implementado; verificado y commiteado en `050d185`

## Contexto

La lista `A` del diff (`0127`, `0137`, `0139`) crece con cada nota y no tenía
forma de acotarla: con varias anotaciones en distintos archivos, encontrar una
por ruta, texto, tipo o línea obligaba a recorrerla. El resto del mux ya usa
filtros literales (`0106`, `0111`); la lista de anotaciones necesitaba el mismo
gesto sin persistencia ni gramática.

## Decisión

1. **Filtro puro:** `diff_annotations::filter_annotations(items, query)` compara
   la consulta en minúsculas contra `path`, `note`, `kind` (`Add`/`Del`/
   `Context`/…) y `file_line` si existe. No busca en `dir`, no usa regex y
   conserva el orden de la lista.
2. **Estado de la lista:** `DiffUi` gana `filter: &str` y
   `editing_filter: bool`. `A` muestra sólo las coincidencias, con encabezado
   `anotaciones · N/M` y, con filtro,
   `anotaciones · N/M · filtro: <texto>`; sin coincidencias,
   `sin coincidencias`; sin notas, `sin anotaciones`.
3. **Teclas en `A`:** `/` o `f` entra a editar (`Char` escribe, `Backspace`
   borra); `Enter` aplica y sale; `Esc` editando limpia y sale; `Esc` fuera
   cierra. `j`/`k` o flechas navegan fuera de edición; `x` borra el seleccionado
   filtrado; `y` copia la selección (viva `path:línea`, stale sólo `path`).
4. **Cursor:** se reajusta al filtrar y al borrar, para no quedar fuera de la
   lista visible.
5. **Persistencia y pies:** el filtro se conserva mientras `A` está abierto y se
   limpia al cerrarlo; no persiste en el diff ni en disco. Editando, el pie es
   `filtro: <texto> · Enter aplica · Esc limpia` y tiene prioridad sobre
   cualquier aviso; fuera de edición,
   `j/k · / filtra · x borra · y ruta:línea · Esc vuelve`. Al entrar a editar se
   limpia el aviso.
6. **Encabezado sin resumen:** mientras `A` está abierto no se dibuja el resumen
   del diff, así el encabezado de anotaciones no arrastra cola ni compite por el
   ancho.

## Alcance explícito

- Una tecla de edición (`/`/`f`); sin `--json`, dependencias, daemon, protocolo
  ni modelo.
- Sin regex ni búsqueda en `dir`; sin filtro persistente.
- No cambia el export ni el formato del handoff, ni `diff.rs`/`fan.rs`/PTY.
- El filtro no borra ni modifica notas: sólo decide qué se ve.

## Tests

- `crates/harpe-tui/tests/annotation_filter.rs` NUEVO, 5/5: coincidencia por
  ruta/nota/tipo/línea sin mayúsculas, filtro vacío y sin coincidencias con orden,
  lista renderizada con conteo, pie de edición y `sin coincidencias` sin cerrar.
- `annotations` 8/8, `diff_annotations` 6/6 y `diff_numbers` 6/6 sin regresión;
  la lib de `harpe-tui` pasa a 145/145 y `keys_cli` sigue en 3/3.
- `verify-all` pasa de 129 a 130 targets y queda en verde.

## Verificación (Windows, 2026-12-03)

- PTY real: 4 notas, filtro `del` (1/4), búsqueda por nota, línea y mayúsculas;
  `Enter` aplica y `Esc` limpia o cierra; sin coincidencias; `x` con cursor; `y`
  copia viva y stale; encabezado sin cola; pie de edición sobre un aviso; 80 y
  118 columnas; el filtro no persiste.
- `verify-all` 130/130; `fmt`, `clippy -D warnings` y `build --release` en verde.

## Consecuencias

- Encontrar una nota en una lista larga deja de ser un recorrido: la consulta
  acota por archivo, texto, tipo o línea.
- El filtro es de la lista y no del diff: se limpia al cerrar y no altera el
  export ni las notas.
- El pie de edición manda sobre el aviso y el encabezado no arrastra el resumen,
  así la lista se lee completa en 80 columnas.
- Un filtro persistente o con gramática sería otra decisión.
