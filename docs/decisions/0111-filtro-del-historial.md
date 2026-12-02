# 0111 — Filtro del historial

Fecha: 2026-12-02
Estado: implementado; verificado y commiteado en `c53d67f`

## Contexto

`0108` dio al mux un historial de hasta 20 avisos con tiempo relativo, detalle y
copia; `0109` sumó los avisos del picker con su origen. Con veinte entradas y
errores entremezclados, recorrer con `j/k` para encontrar un `no se retiró` o los
avisos de `picker` es lento. `0106` ya probó un filtro literal en el inventario:
una subcadena, sin gramática, sobre los campos visibles.

El historial se actualiza en vivo: el `NoticeLog` puede recibir una entrada nueva
mientras el overlay está abierto. El filtro debe convivir con eso: mantenerse,
reaplicarse y no perder el foco.

## Decisión

1. **`/` con el detalle cerrado abre una barra literal dentro del historial.**
   Cada carácter filtra en vivo las entradas cuyo texto u origen (`mux`/`picker`)
   contiene la consulta, sin distinguir mayúsculas. La edad (`hace 3 s`) no se
   filtra: cambia con el reloj y no es un dato estable; `hace` como consulta no
   encuentra nada salvo que el texto lo diga.
2. **Mientras se edita**, `j`/`k`/`y`/`i` son texto. Los caracteres escriben
   (tope 40), `Backspace` borra, las flechas mueven el cursor por las visibles,
   `Enter` aplica y cierra conservando la consulta, y `Esc` la limpia y cierra.
3. **Aplicada, la navegación es sobre lo visible:** `j`/`k` o flechas recorren
   sólo las que coinciden; `Enter`/`i` abre el detalle de la enfocada; `y` copia
   su texto; `/` vuelve a editar conservando la consulta; `Esc`/`h` cierra el
   historial y descarta la consulta; al reabrir con `Prefijo+h` empieza sin
   filtro.
4. **Con el detalle abierto `/` no se abre.** El detalle conserva `j`/`k` para
   desplazar, `y` para copiar e `i`/`Esc` para volver; el filtro sigue aplicado
   detrás y al volver la lista mantiene consulta y foco.
5. **Conteo y vacío:** título `Avisos · V/T` con consulta (`Avisos · T` sin
   ella); sin coincidencias, `Sin coincidencias`, cursor 0 y `Enter`/`i`/`y` no
   hacen nada. Pie `filtro: <consulta>` aplicada y `Enter aplica · Esc limpia`
   mientras se edita.
6. **El historial es en vivo:** una entrada nueva se agrega arriba; si coincide,
   aparece y el total sube, y el filtro se mantiene. El cursor sigue a la entrada
   enfocada por su instante y texto, no por posición; si esa entrada desaparece
   por el tope de 20, se ajusta a la más cercana. El detalle abierto no cambia
   por una entrada nueva.
7. **Sin búsqueda por gramática, filtro por origen con prefijo, orden distinto,
   persistencia ni teclas globales.** El `/` del historial es contextual y no
   toca el del visor, el picker ni el inventario.

## Alcance explícito

- No se filtra por edad ni por posición; sólo por texto y origen.
- No hay prefijos (`origen:picker`), negación ni varias cláusulas: subcadena
  literal.
- No se guarda la consulta al cerrar el historial ni en el layout.
- No se agrega scroll horizontal ni paginación: la ventana sigue el cursor sobre
  las visibles.
- No se copia automáticamente al filtrar; `y` es explícito.
- No se cambia el detalle, la copia, el tiempo relativo ni el registro de
  `0108`/`0109`.
- Sin daemon, protocolo, modelo, hooks ni configuración global.

## Tests

- `crates/harpe-tui/src/history.rs` pasa de 44 a 45 con
  `the_history_filter_matches_text_and_origin_but_not_the_age`: `matches`
  encuentra por palabra del texto y por `picker`/`mux` sin mayúsculas; no
  encuentra `hace 3 s` (la edad no está en la cadena) ni una consulta vacía (no
  filtra); `visible` devuelve índices en el orden del historial y vacío sin
  coincidencias.
- La interacción de teclas del overlay se verificó en la PTY; no hay estado
  nuevo extraído.
- `picker_filter` 61, `tabs` 10, `tab_management` 15, `keys_cli` 3,
  `help_overlay` 6, `delegated_panel` 5, `delegate` 24, `value` 7, `list` 5,
  `delegate_prune` 2 y `delegate_list` 3. `OK targets: 110`.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all` en verde.

## Verificación (Windows, 2026-12-02)

- 6 avisos (4 de mux, 2 de picker): `Ctrl+B h` → `Avisos · 6`; `/picker` →
  `Avisos · 2/6`, pie `/picker · Enter aplica · Esc limpia`; `Enter` → pie
  `filtro: picker`; `j` y `Enter` abren el detalle (`origen: picker`); `Esc`
  vuelve a `2/6`; `y` copia 134 bytes sin el prefijo; `Esc` cierra y al reabrir
  sale `Avisos · 6` sin filtro.
- `/no se retiró` → `1/6`; una consulta sin coincidencias → `0/6`,
  `Sin coincidencias`, cursor 0 y acciones sin efecto; `Backspace` y `Esc`
  limpian.
- En vivo: con `PICKER` aplicado llegó un aviso del mux; el total subió
  (`2/6` → `2/7`) y la lista filtrada siguió con 2. Con `mux` y el cursor en
  `queda un tab` llegó otro aviso: apareció arriba (`6/8`), el filtro se mantuvo
  y `y` copió `queda un tab` (el cursor siguió en la entrada anterior).
- `/hace` → `0/6`; `/mux` → `4/6`; `/picker` → `2/6`; `/PICKER` → `2/6`.
- Con el detalle abierto, `/` no abre; `j`/`k` desplazan; al volver, la lista
  sigue `2/6` con `filtro: PICKER`.
- A 118 y 80 columnas el título `V/T`, la barra y el pie no pisan la lista; al
  aplicar el filtro la ventana mantuvo la misma entrada (27 s → 36 s) y el cursor
  quedó en ella.

## Consecuencias

- Encontrar un error entre veinte avisos deja de ser un recorrido: una subcadena
  sobre texto u origen lo aísla, y el detalle y la copia siguen a mano.
- El filtro es del historial y no del mux: no cambia el toast, el registro, la
  copia ni el detalle; al cerrar se descarta.
- La edad no se filtra porque no es un campo estable; el origen sí, y
  `picker`/`mux` son las dos palabras útiles.
- El historial en vivo mantiene la consulta y el foco cuando entra una entrada
  nueva, sin recargar ni perder el detalle.
- Una gramática por prefijos o un filtro persistente sería otra decisión.
