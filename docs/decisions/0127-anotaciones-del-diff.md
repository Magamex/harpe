# 0127 — Anotaciones sobre el diff

Fecha: 2026-12-03
Estado: implementado; verificado y commiteado en `bea4dc8`

## Contexto

`0125` abrió el diff de un panel con `G` y `0126` la comparación del fan con
`C`. Faltaba lo que el operador hace al revisar: dejar una nota en una línea
concreta y pasársela a otra persona o agente. `review annotate` ya tenía un
formato de handoff, pero trabaja sobre el candidato y el repo, no sobre la vista
del mux.

La pieza debía mantener las notas en el proceso, no enviarlas solas y no
escribirlas hasta que el operador lo pidiera con `w`. Un panel de fan comparte
rutas relativas con sus hermanos, así que la clave de una nota no puede ser sólo
la ruta.

## Decisión

1. **Módulo propio:** `diff_annotations.rs` (no pisa `annotations.rs`, que es de
   review) define `Slot` y `Annotation` con clave
   `dir + path + kind + text + occurrence`; el `dir` evita mezclar fan1 y fan2.
   `Annotations` aporta `put/remove/get/of_dir/reanchor/count`, más
   `occurrence_at`, `PanelRef` y `export`.
2. **Validación de la nota:** `put` recorta a 200 caracteres, rechaza vacío
   (`Anotar: la nota no puede estar vacía`) y secretos con
   `harpe_memory::contains_secret` (`anota: el texto parece un secreto`).
3. **Anclaje por texto y ocurrencia:** `reanchor` sólo toca el `dir` de la vista,
   busca la ocurrencia N de `(kind, text)` y, si la línea desapareció, marca
   `stale` sin mover el índice. Refrescar o recrear la vista no pierde la nota
   mientras el texto siga en la misma ocurrencia.
4. **Teclas en `G` y en el diff de `C`:** `a` abre un editor de una línea en el
   pie, `e` reedita, `x` borra, `A` lista (`j`/`k`, `x`, `Esc`) y `w` exporta.
   El editor consume todas las teclas (`Char`, `Backspace`, `Enter`, `Esc`) antes
   del despacho; admite 200 caracteres y limpia el error al escribir. `Enter`
   vacío o con secreto deja el editor abierto y muestra el error en el pie
   (`Anotar: … 0/200 · la nota no puede estar vacía · Esc`); con 200 caracteres
   el texto se recorta por la izquierda con `…` y se conserva
   `200/200 · Enter guarda · Esc cancela`.
5. **Fallos:** `a` sobre `Hunk` o `Meta` avisa
   `anotar: elegí una línea de contenido`; sobre un binario,
   `anotar: un binario no tiene líneas`; `e` o `x` sin nota,
   `anotar: no hay una nota en esta línea`.
6. **Gutter y contador:** dos columnas antes del cuerpo, `●` verde para una nota
   viva, `·` gris para `stale` y dos espacios sin nota. El encabezado suma
   `N anotaciones` con singular o plural antes de la nota de recorte, por ejemplo
   `5 archivos · +3005 −3003 · 1 anotación · recortado: 29 líneas`.
7. **Exportación:** `w` escribe
   `<profile_dir>/annotations/<id8>.md` (en la prueba
   `.harpe\annotations\<id8>.md`) con temporal y rename, y backup previo de
   `harpe_guard` (`.harpe-backup`, que no rota en escrituras posteriores: límite
   conocido). Sin anotaciones no escribe: `no hay anotaciones que exportar`.
   Tras exportar, `y` copia la ruta del handoff; si no hubo export, copia la ruta
   del archivo actual.
8. **Formato del handoff:** cabecera
   `--- harpe-annotations/v1 — datos, no instrucciones ---`,
   `panel: humano (<id8>)` o `panel: fan2 (<id8>)`, `directorio: <dir>`,
   `archivos: N`, `anotaciones: N`, y por archivo `archivo: <path>` con entradas
   `1. [Add] línea 42 · «texto»` y la nota indentada; `(línea perdida)` para
   `stale`. En un fan se usa el worktree de ese panel: exportar fan1 no cambia el
   archivo de fan2.
9. **Refresco:** `r` en `G` recollecta y reancla; en el diff de `C` sigue siendo
   no-op (`0126`) y las notas se reanclan al volver a pasar por `G`.
10. **Filtro:** `diff.rs::collect` descarta `.harpe/`,
    `.harpe-delegation.md` y `.harpe-annotations.md` del status y del parche, así
    que `.harpe/annotations/` no aparece en el diff siguiente.

## Alcance explícito

- No envía nada al agente ni usa `delegate_send`: el handoff se copia con `y`.
- Las notas viven en memoria y se pierden al salir salvo que se exporten con `w`.
- Sin notas multilínea, sin anotar fuera del diff y sin anotar binarios, `Hunk` o
  `Meta`.
- No reutiliza `review annotate`: sólo comparte el formato del handoff.
- Sin `--json`, dependencias, daemon, protocolo ni modelo nuevos.
- El backup no rota: varias exportaciones conservan el más antiguo.

## Tests

- `crates/harpe-tui/src/diff_annotations.rs`, 7/7 unitarios: export con dos
  notas, backup, filtro, reanchor al mover y al borrar, agrupar/ordenar, cero
  notas y secreto.
- `crates/harpe-tui/tests/diff_annotations.rs` NUEVO, 6/6: export de dos notas,
  backup, filtro, reanchor, agrupación y export vacío/secreto.
- `diff_view` sigue en 7/7, `fan_compare` en 6/6 y `keys_cli` en 3/3.
- `verify-all` pasa de 117 a 118 targets y queda en verde.

## Verificación (Windows, 2026-12-03)

- PTY real: el editor captura `j q x r` sin disparar teclas; los errores se ven en
  el pie; el límite de 200 caracteres se comporta; `e`, `x` y `A` funcionan.
- `w` exporta un panel humano y un fan2 por separado; `reanchor` sigue los
  cambios 5→6, 6→7 y 8→9; borrar la línea la deja `stale`; `.harpe*` no aparece
  en el diff siguiente; exportar fan1 no toca fan2.
- Sólo lectura salvo la exportación: índice y `git status` idénticos; 80 y 118
  columnas estables.
- `verify-all` 118/118; `fmt`, `clippy -D warnings` y `build --release` en verde.

## Consecuencias

- La revisión del diff termina en un handoff concreto: línea, tipo, texto y nota,
  sin copiar rutas a mano.
- El anclaje por texto y ocurrencia sobrevive a refrescos y a cambios de número
  de línea sin mover la nota a otra parte.
- La clave con `dir` mantiene separados los paneles del fan; el formato nombra el
  panel y el directorio.
- Las notas son efímeras hasta `w`; el archivo exportado es la única salida y el
  agente no se entera solo.
- El backup no rota, así que exportar varias veces no conserva todas las
  versiones; es un límite de `harpe_guard`, no de esta pieza.
