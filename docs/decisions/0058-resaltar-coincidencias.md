# 0058 — Resaltar coincidencias de búsqueda en el grid

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `0329537`

## Contexto

`0051` añadió la búsqueda literal en el mux y `0055` la llevó al visor
adjunto. En ambos casos `Enter` salta a la coincidencia y el contador `?i/n`
dice cuántas hay, pero el texto encontrado no se distingue del resto del grid:
hay que leer el prompt y saltar para saber dónde cayó. El estado de búsqueda ya
es compartido en `harpe-client::search`, así que el resaltado puede añadirse sin
duplicar la lógica ni tocar el daemon.

## Decisión

1. **Mapeo puro y compartido.** `harpe_client::search::highlight_rows` convierte
   la lista congelada de `SearchMatch` en celdas `(fila, primera, última)` del
   viewport. Usa la longitud del query (tope de 64 caracteres), sigue filas
   envueltas en la siguiente fila de la rejilla, recorta scrollback y scroll
   horizontal y devuelve `HighlightRows { matches, current }`: todos los
   hallazgos y el subconjunto seleccionado.
2. **Congelación intacta.** El resaltado se deriva sólo de `SearchState`; la
   nueva salida del hijo no añade ni mueve marcas hasta que cambia el query y
   `refresh` sustituye la lista. No se relee el grid para buscar de nuevo.
3. **Dos estilos.** Las coincidencias se subrayan (`Modifier::UNDERLINED`) y la
   seleccionada además se invierte (`Modifier::REVERSED`). El texto y los
   colores del hijo no se cambian; sólo se añaden modificadores a la celda ya
   pintada, igual que hace la selección de copia.
4. **Visor.** `Renderer::draw_if_changed_with_search` pinta las marcas y la
   barra en el mismo frame. Un cambio de query, de selección o de recorte
   fuerza un frame aunque el PTY esté quieto; cerrar la búsqueda quita las
   marcas y deja la caché de frames en reposo. La ayuda (`F1`) y la copia (`F4`)
   siguen teniendo prioridad sobre la barra.
5. **Mux.** Justo después de pintar el viewport del panel dueño de la búsqueda
   se aplican los mismos rangos, con el offset propio del panel. El título ya
   llevaba `?i/n` (`0051`) y sigue igual: el resaltado es pintura, no un marker
   nuevo ni una clave nueva.
6. **Sin piezas nuevas.** Sin daemon, protocolo, hooks, configuración global,
   dependencias, archivos nuevos en el repo ni llamada a modelo. Las teclas no
   cambian: `Prefijo+/`, `Enter`, `Esc` y `Prefijo+]/[` en el mux; `F2`, `F3`,
   `Mayús+F3`, `Enter` y `Esc` en el visor.

## Alcance explícito

- El resaltado vive mientras la barra está abierta; `Esc` lo quita junto con
  ella. La navegación con `Prefijo+]/[` sigue guiándose por el contador del
  título, como en `0051`.
- Se asume una celda por carácter y filas de la anchura del PTY; caracteres
   anchos o combinantes pueden desplazar el subrayado una celda. No se ha
  cambiado el emulador para corregirlo.
- Los estilos se comprueban con `TestBackend`; la lectura de pantalla de Orca
  quita los atributos SGR, así que en PTY se verifica el cableado y el estado,
  no el byte de subrayado.

## Tests

- `crates/harpe-client/tests/search_highlight.rs`: 5 contratos — todas las
  coincidencias y la actual; recorte por scrollback y scroll horizontal;
  coincidencia envuelta que cruza filas; cierre/query vacío sin marcas; la
  lista congelada no cambia con nueva salida y la navegación sólo mueve `current`.
- `crates/harpe-client/tests/search_render.rs`: 2 contratos — el renderer pinta
  inversión y subrayado y fuerza un frame al cambiar la selección; cerrar quita
  el resalto y conserva la caché en reposo.
- Los contratos previos de `viewer_search.rs`, `search.rs`, `render.rs`,
  `help_overlay.rs` y `viewer_help.rs` siguen en verde.

## Verificación (Windows, 2026-11-30)

- Tests primero: los contratos fallaron antes de la implementación con
  `no highlight_rows in search` y `no draw_if_changed_with_search`. Un error
  intermedio del propio contrato corregía el recuento al definir `matches` como
  conjunto completo y `current` como subconjunto, y otro corregía el recorte
  cuando sólo una parte de la coincidencia sigue visible.
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
  -D warnings`, `target/verify-all.ps1` (`OK targets: 99`, `Failed targets: 0`)
  y `cargo build --release`: en verde.
- Visor en PTY real (`target/viewer-highlight-run.ps1`) con `RESALTO_UNO` y
  `RESALTO_DOS`: `F2` abrió la barra, teclear `resalto` mostró `?1/2`, `F3`
  pasó a `?2/2`, `Enter` saltó, `Esc` cerró sin dejar barra y `echo
  LLEGO_RESALTO` llegó al hijo. Las celdas subrayadas/invertidas se comprueban
  en el test de renderer, no en la lectura de pantalla.
- Mux en PTY real (`target/mux-highlight-run.ps1`): `Ctrl+B`, `/` y `resalto`
  mostraron `/resalto ?1/2` con las dos líneas visibles en el panel; `Esc`
  cerró y `echo LLEGO_MUX` llegó al hijo.
- Los dos daemons privados y las dos terminales de verificación quedaron
  cerrados. Los guiones temporales viven bajo `target/`.

## Consecuencias

- Un mismo `highlight_rows` da la geometría al visor y al mux: cambiar el
  recorte o el estilo no necesita dos cambios.
- La caché del visor distingue ahora barra normal, búsqueda con marcas, ayuda y
  copia, así que cambiar de overlay no deja un frame viejo.
- Si en el futuro se quiere que el resaltado sobreviva a `Esc`, basta con dejar
  de condicionar las marcas a `search.open`; el contrato de cierre habría de
  cambiar con él.
