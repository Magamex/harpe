# 0092 — Texto largo legible en el mux

Fecha: 2026-12-01
Estado: implementado; verificado y commiteado en `4474e68`

## Contexto

`0091` añadió la confirmación de retiro con la ruta completa del worktree, que
es el objeto destructivo. En un modal de 70 columnas esa ruta no cabe: ratatui
la recorta en el ancho sin marca, así que el operador ve un prefijo y no puede
saber si la cola se perdió. El aviso superior (`delegación retirada: <ruta>`,
`layout guardado en <ruta>`) tenía el mismo problema. El resto del mux ya usaba
`…` para acotar (`flat_bounded` en el picker y `bound` en los avisos de
decisión); estas dos superficies quedaron fuera.

## Decisión

1. **La ruta del modal se envuelve, no se corta.**
   `wrap_route(route, width, max_lines)` aplana caracteres de control, llena
   líneas hasta `width` y prefiere cortar después de `\` o `/` para no partir un
   componente; un componente más largo que el ancho se parte por carácter.
   Devuelve hasta
   `max_lines` líneas; si sobra texto, la última termina en `…`. Con la ruta
   máxima del candidato (260) y 4 líneas de 68 entra completa.
2. **El modal de retiro compone pregunta, comando y ruta envuelta.** El comando
   se acota con `flat_bounded`, como el resumen de `D`; la ruta ocupa hasta 4
   líneas y después va la frase «cierra el panel y borra el worktree»; el pie
   `y retira · n/Esc vuelve` sigue en la última fila. No cambia el rectángulo del
   modal ni el alto del picker.
3. **El aviso superior marca el recorte con `clip_tail(text, width)`.** Aplana
   controles y, si no cabe, aplica una política por contenido: un aviso SIN `\`
   ni `/` conserva el PRINCIPIO y termina en `…` (comportamiento previo); un
   aviso CON `\` o `/` conserva la COLA y antepone `…`, porque en los avisos con
   ruta lo que identifica está al final. Si cabe, el texto queda intacto. Se
   aplica al `right_label` con el ancho real de `ws`.
4. **Un solo marcador para el cromo del mux: `…`.** No se toca `tail_preview`,
   que por `0068` conserva su `.` inicial en los formularios.
5. **Sin teclas, geometría ni otro estado.** Sin daemon, protocolo, hooks,
   configuración global ni dependencias nuevas; tampoco se guarda la ruta en el
   picker ni se copia al portapapeles. `flat_bounded` pasa a `pub(crate)` para
   compartirse.

## Alcance explícito

- No se envuelve el aviso superior ni el título del picker: sólo se marca el
  recorte.
- No se cambia la geometría de `picker_rect` ni el número de filas del modal.
- No se muestran rutas en filas normales del picker; sigue siendo sólo la
  confirmación de retiro.
- No se toca `PendingDelegate::summary`, `tail_preview`, el handoff ni la vista
  de copia.
- Sin daemon, protocolo, modelo, hooks ni configuración global.

## Tests

- `crates/harpe-tui/tests/picker_filter.rs` pasa de 45 a 46 con
  `wrap_route_keeps_routes_readable_and_never_loses_text`: ruta corta intacta;
  unos 150 caracteres repartidos sin perder un carácter y con la cola
  conservada; corte tras separador; controles aplanados; `\` y `/`; y con 40
  caracteres en 2 líneas de 10, la última termina en `…`.
- La lib de `harpe-tui` pasa de 32 a 33 con
  `clip_tail_keeps_the_head_of_text_and_the_tail_of_a_route`: corto igual;
  texto largo normal conserva principio y `…`; ruta con `/` o `\` conserva cola
  y `…`; controles y ancho 0.
- `keys_cli` sigue en 3. Sin archivos nuevos: `OK targets: 109`.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all` en verde.

## Verificación (Windows, 2026-12-01)

- PTY real con una ruta de trabajo de 113 caracteres: a 118 columnas el modal
  muestra la ruta en 3 líneas con el nombre final completo y sin `…`; la frase y
  el pie siguen visibles; `n` no toca el worktree.
- A 80 columnas la ruta sigue en 3 líneas legibles, con modal de 66 de ancho y
  sin filas pisadas. Con una ruta de 186 caracteres cabe en 4 líneas completas;
  a 60 columnas la cuarta termina en `…` y `y` retira sólo lo confirmado.
- En este Windows no se pudo fabricar una ruta de 244–260 caracteres: `git init`
  falla con `Filename too long`. Ese límite queda cubierto por el test de
  `wrap_route`.
- Aviso superior: con ruta se ve `…-dd9b80db`; `sesión cerrada` en una barra de
  10 columnas se ve `sesión ce…` (principio más `…`), como antes del cambio.
- Regresión: `D` con ruta corta conserva su resumen; `v` sigue abriendo el
  handoff y el desplazamiento se mantiene.

## Consecuencias

- La confirmación destructiva muestra el objeto completo, hasta 4 líneas, y el
  aviso indica cuándo se recortó.
- `…` queda como marcador único del cromo del mux; los formularios conservan su
  `.` por contrato de `0068`.
- El modal no crece: sólo cambia el reparto de sus líneas, así que terminales
  chicas siguen viendo el pie.
- Envolver el aviso o mostrar la ruta completa en una fila sería otra decisión:
  aquí se eligió marcar, no crecer.
- El caso de ancho muy chico pierde texto por definición; el criterio (cabeza
  para texto, cola para rutas) queda fijado por test.
