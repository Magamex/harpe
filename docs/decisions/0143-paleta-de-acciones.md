# 0143 — Paleta de acciones

Fecha: 2026-12-03
Estado: implementado; verificado y commiteado en `7561c9c`

## Contexto

El mux ya tiene muchas teclas de prefijo: diff, cola, zoom, bandeja, búsqueda,
confianza, tabs, workspaces y más. Recordar cuál es cuál exige consultar la
ayuda, y la ayuda no filtra. Faltaba una forma de descubrir y ejecutar una acción
por nombre sin memorizar el atajo ni aprender una tecla nueva por función.

La paleta debía ser sólo un índice de acciones existentes: nada de comportamiento
nuevo ni de atajos que no estuvieran ya.

## Decisión

1. **Entrada:** `Prefijo+:` abre una paleta buscable, sólo sin otro overlay
   abierto; `Esc` cierra. No contiene `Quit`/`Detach` ni la propia paleta, y no
   agrega acciones nuevas.
2. **Registro:** una entrada por `MuxAction` existente, con nombre, atajo,
   descripción y grupo (`Panel`, `Vista`, `Tabs`, `Workspaces`, `Sesión`):
   diff `G`, comparar `C`, zoom `Z`, salida `O`, buscar `X`, capacidades `K`,
   confianza `Y`, ayuda `?`, historial `h`, cola `i`, difundir `B`, bandeja `I`,
   prompt `P`, panel `n`/`p`, layout `Espacio`, mover `m`, tabs
   `c`/`a`/`x`/`t`/`T`/`r`/`R`, workspaces `w`/`W`/`N` y guardar `s`.
3. **Filtro:** subcadena case-insensitive sobre nombre, descripción y atajo; sin
   fuzzy. Vacío muestra el registro en orden de grupo; el tope es 12 filas con
   `+N`; la consulta admite hasta 64 caracteres, incluidos espacios
   (`bandeja de pendientes`).
4. **Teclas:** `j`/`k` se escriben en la consulta; la navegación es con flechas y
   `PgUp`/`PgDn`. `Enter` cierra la paleta **antes** de despachar y encola la
   misma `MuxAction` que produce la tecla. Se reutilizan guardas, avisos y
   confirmaciones: `C` fuera de un fan avisa, `s` pide `y/N`, `Z` hace zoom.
   `pending_action` transporta la acción al despacho habitual.
5. **UI:** 64 columnas, título `paleta`, consulta `› <texto>`, filas con nombre y
   atajo a la derecha, separador de grupo, descripción de la seleccionada,
   `+N más`, `sin coincidencias` y pie
   `N/M · Enter ejecuta · Esc cierra`. La ayuda suma `: paleta`.

## Alcance explícito

- Una tecla nueva (`:`); sin `--json`, dependencias, daemon, protocolo ni modelo.
- No hay acciones nuevas ni parametrizadas, favoritos, historial ni fuzzy.
- Sin persistencia: la paleta vive en memoria y se cierra al ejecutar.
- No cambia ninguna tecla existente; el despacho es el mismo `match`.
- `Quit` y `Detach` quedan fuera: cerrar o desadjuntar no se descubre por paleta.

## Tests

- `crates/harpe-tui/tests/palette.rs` NUEVO, 4/4: registro sin duplicados,
  filtros por `diff`/`guardar`/`G`/mayúsculas, vacío y sin coincidencias,
  `accept`/cursor, tope de 12, atajos presentes en la ayuda, misma acción que la
  tecla y render a 64/80/118 columnas.
- La lib de `harpe-tui` pasa a 159/159 y `keys_cli` sigue en 3/3.
- `verify-all` pasa de 132 a 133 targets y queda en verde.

## Verificación (Windows, 2026-12-03)

- PTY real: búsquedas `comp`, `bandeja`, `guardar`, `diff`, `zoom`, `confianza` y
  `buscar`; `Enter` respeta guardas; `N` en guardar; con picker abierto no se
  abre; `?`; 80 y 118 columnas; `j` se puede escribir en la consulta.
- `verify-all` 133/133; `fmt`, `clippy -D warnings` y `build --release` en verde.

## Consecuencias

- Descubrir una acción deja de exigir memorizar el prefijo: se busca por nombre,
  descripción o atajo.
- La paleta no duplica comportamiento: cada fila despacha la misma `MuxAction` y
  hereda sus guardas, avisos y confirmaciones.
- `j`/`k` escriben en la consulta y la navegación queda en flechas y páginas, lo
  que evita ambigüedad entre buscar y moverse.
- El tope y el grupo mantienen la lista acotada; la paleta no reemplaza la ayuda
  ni el historial.
- Acciones nuevas o parametrizadas exigirían tocar el registro y su despacho, no
  la paleta por sí sola.
