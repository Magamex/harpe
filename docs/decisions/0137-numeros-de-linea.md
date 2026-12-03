# 0137 — Números de línea reales

Fecha: 2026-12-03
Estado: implementado; verificado y commiteado en `8b72da5`

## Contexto

El diff del mux (`0125`) y sus anotaciones (`0127`) numeraban por el índice de
la vista: la línea 42 de un archivo podía ser la 7 del fragmento mostrado. El
handoff exportaba esa posición interna, que no sirve para abrir el archivo ni
para hablar con otra persona.

La pieza separa la fila del diff de su número real, sin cambiar la semántica de
`Status`, `DiffView` ni `parse_patch`, y sin doble columna.

## Decisión

1. **`DiffRow { kind, text, line: Option<u32> }`:** `DiffFile.lines` pasa a
   `Vec<DiffRow>`; `DiffLine`, `Status`, `DiffView`, `parse_patch` y `collect`
   conservan su semántica. La fila es la única fuente de verdad, sin un vector
   paralelo de números.
2. **Parser de hunks:** entiende `@@ -a,b +c,d @@` y la forma corta (`old = a`,
   `new = c`). `Add` usa e incrementa `new`; `Del` usa e incrementa `old`;
   `Context` usa `new` e incrementa ambos. `\ No newline`, `diff --git`,
   `index`, `+++`, `---`, `rename` y `Binary files` no numeran ni incrementan.
   Cada hunk reinicia el contador; un `@@` ilegible deja `None` en su bloque. Un
   archivo nuevo (`-0,0`) y uno borrado (`+0,0`) numeran bien, y el preview de
   untracked numera 1..N.
3. **Gutter de una columna real:** en `Add`/`Context` muestra el número nuevo y
   en `Del` el viejo; alineado a la derecha, gris, con ancho según los dígitos
   reales del archivo (mínimo 3, tope 10). `Hunk` y `Meta` dejan el hueco fijo.
   Después van la marca `●` de anotación y el prefijo del texto. El recorte de
   texto y el layout de 64 columnas no cambian.
4. **El hash del fan ignora la línea:** `fan::change_hash` sigue comparando
   `kind + text`; dos paneles con el mismo cambio en líneas distintas quedan
   `Equal`. La comparación es de contenido, no de posición.
5. **Anotaciones con `file_line`:** `Annotation` y `Slot` ganan
   `file_line: Option<u32>`; la identidad sigue siendo
   `dir + path + kind + text + occurrence`, no la línea. `put` guarda la línea de
   la fila; `reanchor` actualiza índice y `file_line`; una anotación `stale`
   conserva el último número. `line_label` centraliza el texto para lista y
   export.
6. **Export y lista:** el handoff dice `1. [Add] línea 42 · «texto»` con la línea
   real; una `stale` dice `línea 42 (perdida)` y sin número, `línea ?`. El
   encabezado, `archivo:`, la numeración global y la nota indentada no cambian.
   La lista `A` muestra `<archivo> · línea 42 · <nota>`.
7. **Stale fuera del gutter:** tras el ajuste de Tester, una anotación `stale` no
   se dibuja en el gutter, porque el índice guardado podría caer en otra fila;
   sigue en `A` y en el export como `(perdida)`. La viva conserva `●` y su
   número.

## Alcance explícito

- Sin tecla nueva, sin `--json`, sin dependencias, daemon, protocolo ni modelo.
- Una sola columna de número: no hay vista doble `old`/`new` ni salto «ir a la
  línea» desde el diff.
- Sin regex ni parser de diffs combinados: lo que no se entiende degrada a
  `None` en vez de inventar un número.
- El formato del handoff cambia sólo en el número; el resto del bloque es igual.
- El hash y la comparación del fan no cambian.

## Tests

- `diff` unitarios 10/10: parser, headers, binario, untracked y numeración.
- `diff_numbers.rs` NUEVO, 6/6: seis dígitos alineados, `Add`/`Context`/`Del`,
  untracked 1..N, lista `A` y fan `Equal`.
- `diff_view` sigue en 7/7, `annotations` en 8/8 y `diff_annotations` en 6/6; la
  lib de `harpe-tui` pasa a 136/136.
- `verify-all` pasa de 126 a 127 targets y queda en verde.

## Verificación (Windows, 2026-12-03)

- PTY real: dos hunks (10/100), `Del` con línea vieja, contexto, untracked 1..N,
  `\ No newline`, binario, seis dígitos alineados, anotación en 100/42 real,
  reanchor 100→101, stale sin marca en el gutter, `Del` 7 y fan `igual`.
- `verify-all` 127/127; `fmt`, `clippy -D warnings` y `build --release` en verde.

## Consecuencias

- El número que se ve y el que exporta el handoff son el del archivo, no el
  índice del fragmento.
- La fila única evita desincronizar texto y número; el parser degrada sin romper
  la vista.
- La anotación sigue anclada al contenido y la ocurrencia, así que un cambio de
  línea no la pierde; la `stale` se informa en la lista y el export, no en el
  gutter.
- El fan compara contenido: el mismo cambio en otra línea sigue siendo igual.
- La columna doble de `old`/`new` o el salto a la línea serían otra decisión.
