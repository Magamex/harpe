# 0144 — Buscar en la salida

Fecha: 2026-12-03
Estado: implementado; verificado y commiteado en `c486aba`

## Contexto

`O` (`0135`) filtra la ventana de salida de un panel y `X` (`0136`) busca entre
paneles del tab, pero dentro de la propia ventana de `O` no se podía buscar una
cadena: había que recorrerla con `j`/`k` o volver al panel. El roadmap A4 pidió
una búsqueda acotada a la salida ya cargada, sin tocar el PTY.

La pieza reutiliza la ventana y el scroll de `O`; no agrega un overlay nuevo ni
busca en vivo.

## Decisión

1. **`output::find_matches(lines, query)`** es puro: substring literal
   case-insensitive sobre las líneas crudas del `Window`, sin regex. Una consulta
   vacía no produce coincidencias.
2. **`/` entra a editar** dentro de `O`. Si el modo era filtrado, pasa a **crudo**
   y avisa `búsqueda en crudo`, porque el filtro no conserva el mapeo entre la
   línea filtrada y la real. `Char`/`Backspace` recalculan; `Enter` editando
   aplica y lleva el scroll a la primera coincidencia; `Esc` editando limpia y
   sale.
3. **Fuera de edición:** `n`/`p` recorren las coincidencias con wrap; `Enter`
   cierra `O`, enfoca el panel y hace `scroll_to_line(window.first + idx)` más
   snapshot; `Esc` cierra sin mover. `/` vuelve a editar.
4. **Sin coincidencias** avisa `sin coincidencias` y no salta; un panel muerto
   muestra `(sin sesión)` y tampoco salta.
5. **Textos:** `buscar: <texto> · N coincidencia(s)`, `búsqueda en crudo`, pie de
   edición `Enter aplica · Esc limpia` y pie normal
   `n/p coincidencia · Enter salta · / busca · Esc cierra`.
6. **Sin tocar el resto:** `t`, `y`, `w`, `r`, `j`/`k`, `PgUp`/`PgDn` y `g`/`G`
   de `O` siguen igual; tampoco cambian el filtro, el PTY en vivo ni el render
   normal.

## Alcance explícito

- Sin tecla de prefijo nueva (`/` dentro de `O`); sin `--json`, dependencias,
  daemon, protocolo ni modelo.
- La búsqueda es sobre la ventana ya cargada, no en vivo; no hay streaming.
- Sin overlay nuevo ni búsqueda global (esa es `X`), sin resaltado persistente,
  sin regex ni persistencia.
- `Enter` salta con la línea real de la ventana, no con la línea del filtro.

## Tests

- `crates/harpe-tui/tests/output_search.rs` NUEVO, 4/4: coincidencias
  case-insensitive, wrap de `n`/`p`, salto con línea real y panel cerrado sin
  coincidencias.
- `output` sigue en 5/5; la lib de `harpe-tui` pasa a 163/163 y `keys_cli` sigue
  en 3/3.
- `verify-all` pasa de 133 a 134 targets y queda en verde.

## Verificación (Windows, 2026-12-03)

- PTY real: 150 líneas con `aguja` en 10/60/120, búsqueda case-insensitive, 3
  coincidencias, `Enter` con scroll `↕95`, `n`/`p` con wrap, filtrado→crudo,
  sin coincidencias, panel cerrado, 80 y 118 columnas y sólo lectura.
- `verify-all` 134/134; `fmt`, `clippy -D warnings` y `build --release` en verde.

## Consecuencias

- Buscar dentro de la salida deja de exigir recorrerla a mano: una consulta
  acota y el salto lleva a la línea real del panel.
- La búsqueda es de la ventana y no del flujo: no altera lo que el agente ve ni
  el render en vivo.
- Pasar a crudo al buscar evita saltar a una línea equivocada cuando el filtro
  reordenó la vista.
- `X` sigue siendo la búsqueda entre paneles; `O` + `/` es la de una salida.
- Resaltado persistente, regex o búsqueda en vivo serían otra decisión.
