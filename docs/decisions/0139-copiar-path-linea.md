# 0139 — Copiar path:línea

Fecha: 2026-12-03
Estado: implementado; verificado y commiteado en `00462b8`

## Contexto

`0137` hizo que el diff mostrara la línea real del archivo. Para llevar esa
referencia a un agente o a un editor había que copiar la ruta con `y` y escribir
el número a mano, o mirar el gutter y transcribirlo. La revisión de diffs pedía
una referencia pegable de una tecla.

La pieza debía limitarse al portapapeles: no abre el archivo, no llama a un
editor y no toca el PTY.

## Decisión

1. **`L` en el diff** (`G` y el modo diff de `C`) copia `<path>:<línea real>` de
   la fila actual. `DiffRow.line` es `None` en `Hunk`, `Meta` y binario: en ese
   caso avisa `esta línea no tiene número` y no copia. `y` sigue copiando sólo la
   ruta.
2. **Lista `A`:** `y` copia la anotación seleccionada. Una nota viva copia
   `<path>:<file_line>`; una `stale` o `(perdida)` copia sólo `<path>`, porque el
   número guardado puede estar viejo. Sin selección no copia.
3. **Aviso en la lista:** el `copiado: …` se muestra en el pie de la lista y se
   limpia al entrar o salir de `A`, así no queda pegado en el diff.
4. **Helper puro:** `diff_annotations::line_ref(path, Option<u32>)` devuelve
   `path:42` o `path`; `diff_line_ref(state)` lo usa para la fila actual. El
   efecto de portapapeles queda en el mux. Sin abrir archivos, editor ni PTY.
5. **Pies y ayuda:** el diff muestra
   `… · j/k n/p g/G r y L ruta:línea · Esc`; la lista,
   `j/k · x borra · y ruta:línea · Esc vuelve`; la ayuda suma `L ruta:línea`.

## Alcance explícito

- Una tecla nueva en el diff (`L`); sin `--json`, dependencias, daemon,
  protocolo ni modelo.
- No abre ni edita el archivo: no llama a `code`, `notepad` ni similar.
- No cambia el `y` del diff ni el de otros overlays.
- No toca el PTY; sólo escribe el portapapeles y muestra el aviso.
- Una línea sin número no inventa un `:0` ni copia la ruta: avisa y no copia.

## Tests

- `crates/harpe-tui/tests/path_line.rs` NUEVO, 5/5: `Add` 42, `Add`/`Context`/
  `Del`, `Hunk`/`Meta`, lista viva y sin línea, y paths con espacios o
  backslash.
- `diff_numbers` 6/6, `diff_annotations` 6/6 y `annotations` 8/8 sin regresión;
  la lib de `harpe-tui` pasa a 143/143 y `keys_cli` sigue en 3/3.
- `verify-all` pasa de 128 a 129 targets y queda en verde.

## Verificación (Windows, 2026-12-03)

- PTY real: `L` copió `big.txt:42`; `Hunk`, `index` y binario avisaron sin
  copiar; en un fan `L` copió `f.txt:42` sin mover el foco; `A` copió la viva
  `big.txt:42` y la stale `big.txt`; los pies se leen a 80 columnas.
- `verify-all` 129/129; `fmt`, `clippy -D warnings` y `build --release` en verde.

## Consecuencias

- Pasar una referencia a un agente o editor deja de exigir transcribir el
  número: el diff copia `path:línea`.
- La lista respeta la incertidumbre de una nota stale: copia la ruta sin un
  número que puede no corresponder.
- El helper compartido mantiene el mismo formato en diff y lista, y el aviso
  local de la lista no contamina el pie del diff.
- Abrir el archivo o el editor desde la referencia sería otra decisión, con sus
  propias guardas.
