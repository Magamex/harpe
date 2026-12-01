# 0095 — El aviso del mux tiene su propia línea

Fecha: 2026-12-01
Estado: implementado; verificado y commiteado en `d75dc67`

## Contexto

La barra superior reserva 34 columnas fijas a la derecha: dos botones de 12
(`[+] nuevo`, `[x] cerrar`) y una franja de 10 para la etiqueta del workspace.
El aviso efímero se dibujaba en esa misma franja, así que nunca pasaba de 10
caracteres: con varios tabs se leía `delegar: …` o `sesión ce…`. `0092` lo hizo
honesto con `clip_tail`, pero no legible. La etiqueta del workspace y los
botones son cromo permanente; el aviso es transitorio (4 s) y merece una
superficie propia.

## Decisión

1. **El aviso se dibuja en una línea superpuesta bajo la barra.**
   `toast_rect(area)` es `Rect::new(area.x, area.y + 1, area.width, 1)` cuando
   hay alto suficiente; si no, no hay toast. Se pinta después de los paneles y
   antes de los overlays (picker, ayuda, modales), con fondo amarillo y texto
   negro, y un margen de un espacio a cada lado. No se reserva una fila fija ni
   se toca el layout: los PTY conservan su tamaño y no hay resize.
2. **La barra superior queda estable.** `right_label` vuelve a ser siempre la
   etiqueta del workspace; tabs, botones y zonas de clic no cambian.
3. **El texto se acota al ancho real.** `toast_label(text, width)` usa
   `clip_tail` sobre `width - 2`; un texto corto se ve completo y uno largo
   conserva la cola de una ruta o el principio de un texto normal, con `…`. Se
   mantienen el límite de 4 s y el reemplazo por el siguiente aviso.
4. **Los avisos con ruta usan la parte que identifica:**
   `retirada: <nombre-del-worktree>` y `layout guardado` sin ruta (el archivo es
   siempre `.harpe/mux-layout.json`); el detalle completo sigue en
   `delegate list`, `trace` y los documentos. Los errores conservan su texto
   acotado.
5. **El toast se descarta con un clic primario sobre esa fila:** oculta el aviso
   y no se reenvía al panel; el resto de clics, el teclado y el ratón en otras
   filas siguen igual. Sin clic, desaparece solo a los 4 s.
6. **`--plain` sigue mostrando el aviso:** oculta estado de agente y evidencia,
   no la confirmación de una acción del operador.
7. **Sin acumulación ni estado nuevo.** Sin teclas nuevas, barra permanente,
   historial, persistencia, daemon, protocolo, hooks ni configuración global.

## Alcance explícito

- No se agrega una barra de estado permanente ni se reserva una fila: el toast se
  superpone y los paneles no se redimensionan.
- No se cambian los textos de error ni se copian rutas completas al aviso; la
  ruta completa sigue en `list` y `trace`.
- No se muestran avisos en el picker, el sidebar ni el visor; esta pieza es sólo
  el mux.
- No se acumulan avisos: el último reemplaza al anterior.
- No se toca la geometría de tabs, botones ni workspace, ni sus pruebas de clic.

## Tests

- La lib de `harpe-tui` pasa de 34 a 36 con
  `toast_rect_and_label_keep_the_notice_readable` (fila siguiente a la barra,
  ancho completo, `None` sin alto; `toast_line` de ancho exacto con margen y
  relleno; texto largo con `…`; la ruta conserva la cola) y
  `retire_notice_uses_the_worktree_name` (nombre, no ruta; un worktree sin
  nombre cae al texto acotado).
- `tabs` 8/8 y `tab_management` 14/14 sin cambios (geometría intacta);
  `keys_cli` 3, `picker_filter` 50, `delegated_panel` 4. Sin archivos nuevos:
  `OK targets: 109`.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all` en verde.

## Verificación (Windows, 2026-12-01)

- PTY real a 80 columnas con 4 paneles: `x` y `y` → la fila 1 es exactamente
  ` sesión cerrada`, amarilla de borde a borde, sin glifos del panel; la barra
  superior queda intacta (`[+] nuevo`, `[x] cerrar`, `ws 1/1`). A los 4 s la
  fila vuelve al panel.
- Delegar y pulsar `b` y `y` → ` retirada: repo-harpe-dd9b80db` completo; a 60
  columnas con un nombre largo queda
  `retirada: repo-76-nombre-extraordinariamente-largo-para-e…`; `list --text`
  conserva la ruta completa.
- `ctrl-b s` y `y` → `layout guardado` (sin ruta); `r` → `picker actualizado`
  completo.
- Un clic primario sobre el toast lo oculta y el panel no recibe el clic; un
  clic en otra fila sigue cambiando el foco. El tamaño de los PTY es idéntico
  antes y después (40x37).
- Overlay: con un aviso vigente, el picker se dibuja completo y el toast queda
  en su fila, sin taparlo.
- Ajuste posterior: `toast_line(text, width)` devuelve exactamente `width`
  caracteres (margen, label y relleno) para que ninguna celda deje ver glifos
  del panel; se reverificó en PTY.

## Consecuencias

- El aviso deja de ser un secreto de 10 columnas: se lee a cualquier ancho y con
  cualquier número de tabs.
- La barra superior gana estabilidad: siempre muestra tabs, botones y workspace,
  sin que un aviso los tape.
- El toast tapa la primera fila visible de los paneles durante 4 s, sin cambiar
  su tamaño ni su contenido; el clic sobre él lo descarta.
- Las rutas completas siguen en `list` y `trace`, no en el aviso; el toast
  prioriza la acción y el nombre del worktree.
- Una barra de estado permanente o un historial de avisos sería otra decisión.
