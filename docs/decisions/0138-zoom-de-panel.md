# 0138 — Zoom de panel

Fecha: 2026-12-03
Estado: implementado; verificado y commiteado en `da61fd3`

## Contexto

El mux reparte el cuerpo entre todos los paneles del tab. Cuando uno necesita
atención —un error largo, un diff, la salida de un agente—, el espacio es poco y
redimensionar el layout entero para mirarlo es desproporcionado. Faltaba una
vista temporal de un solo panel que no cambiara la disposición ni el layout
guardado.

La pieza debía ser transitoria, reversible y no redimensionar los paneles
ocultos: sus PTY no tienen por qué refluir por mirar otro.

## Decisión

1. **`Prefijo+Z` alterna el zoom del panel enfocado:** ocupa todo el cuerpo del
   tab, debajo de la barra de tabs, que sigue visible. Se sale con `Prefijo+Z` o
   con `Esc` cuando no hay overlay. Una `Z` suelta se escribe en el panel, y con
   otro overlay abierto la tecla la consume el overlay; `Esc` cierra primero el
   overlay y después sale del zoom.
2. **Estado transitorio:** `zoom: Option<String>` con el id del panel, en memoria
   y por tab activo. No se guarda en el layout ni en disco. Se poda al cambiar de
   tab, al mover el foco y al cerrar o desaparecer el panel, así que nunca queda
   un índice viejo apuntando a otro panel.
3. **Geometría:** `layout::visible_rects(mode, area, count, zoom)` devuelve sólo
   el rect del body para el panel ampliado; cualquier índice inválido cae al
   layout normal. `pty_size` pasa a ser geometría pura, con mínimo 40×24 y
   recorte al terminal.
4. **Sólo el ampliado se redimensiona:** el panel en zoom recibe el tamaño nuevo
   (en la prueba, 143×57); los ocultos conservan sus `cols/rows` y no refluyen
   (el de 71×24 con una línea de 150 siguió con las mismas 6 filas). Al salir se
   restauran los rects exactos (143×37, 71×24 y 70×24), el foco y el orden.
5. **Mouse:** en zoom el cuerpo va al panel ampliado con coordenadas locales; la
   barra de tabs sigue y no hay clics hacia paneles ocultos.
6. **Tamaños observados:** a 80 columnas el zoom es 78×27 y al volver el panel
   queda 40×26; a 118/120 columnas, 118×37.
7. **Ayuda y alcance:** la ayuda suma `Z zoom` en `mux_help_lines` y en
   `harpe keys --view mux`. Sin textos de estado nuevos y sin persistencia.

## Alcance explícito

- Una tecla nueva (`Z`); sin `--json`, dependencias, daemon, protocolo ni modelo.
- El zoom es transitorio y por tab: no se guarda en el layout ni sobrevive a
  cambiar de tab, foco o panel.
- No hay tecla sin prefijo para el zoom.
- No se toca el layout guardado ni los PTY de los paneles ocultos.
- La barra de tabs y los overlays siguen funcionando por encima.

## Tests

- `crates/harpe-tui/tests/zoom.rs` NUEVO, 5/5: entrar y salir con `Z`/`Esc`,
  escribir en el ampliado, ocultos sin refluir, overlays encima y poda por
  foco/tab/cierre.
- Geometría 6/6: `visible_rects` con zoom válido, foco conservado y restauración
  exacta de los rects.
- La lib de `harpe-tui` pasa a 142/142 y `keys_cli` sigue en 3/3.
- `verify-all` pasa de 127 a 128 targets y queda en verde.

## Verificación (Windows, 2026-12-03)

- PTY real: entrar y salir con `Z`/`Esc`; escribir en el ampliado; el oculto no
  refluye; los overlays se dibujan encima; la poda por foco, tab o cierre
  funciona; el mouse usa coordenadas locales; 80 y 118 columnas; regresiones de
  `G`, `C`, `i`, `B`, `I`, `K`, `O`, `X`, `Y`, `P` y `g`.
- `verify-all` 128/128; `fmt`, `clippy -D warnings` y `build --release` en verde.

## Consecuencias

- Mirar un panel de cerca deja de exigir cambiar el layout o cerrar los demás:
  una tecla amplía y otra vuelve.
- Los paneles ocultos no refluyen, así que el zoom no altera lo que el agente ve
  ni dispara resizes ajenos.
- La restauración es exacta y el foco y el orden se conservan; el zoom no se
  guarda ni aparece en el layout.
- La barra de tabs y los overlays mantienen su lugar, y un `Esc` respeta la capa
  que está encima.
- Un zoom persistente o un layout dedicado sería otra decisión.
