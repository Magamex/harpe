# 0010 — Paneles y layouts sobre el daemon persistente

Fecha: 2026-11-26
Estado: aceptado

## Contexto

`harpe agents` resuelve la supervisión, pero el visor sigue siendo de una sola
sesión: `harpe server attach <id>` toma la pantalla completa. Para que Harpe sea
un multiplexor (y no un sidebar con un visor detrás) hace falta ver varios PTYs
a la vez, darles foco, mandarles teclas y cambiar la geometría sin perder las
sesiones. El documento base pide además memoria muscular de tmux: prefijo y
ciclo de layouts (`even-horizontal`, `even-vertical`, `main-*`, `tiled`).

La decisión anterior de UI se mantiene: `ratatui + crossterm`, pantalla
alternativa, sin GUI nativa hasta la fase 4.

## Decisión

1. **Una conexión por panel.** `session.attach` ya acepta múltiples
   subscribers, así que cada panel abre su propia conexión al pipe, recibe el
   stream de salida y alimenta su propio `Emulator`. Una conexión de control
   separada sondea `session.list` una vez por segundo para los iconos de estado;
   las conexiones adjuntas solo transportan `input` y `resize`. Cada conexión
   recibe su propio slice del presupuesto de 8 ms: con un deadline compartido,
   un primer panel inactivo consumía todo el tiempo y los posteriores nunca se
   sondeaban.
2. **Render por rectángulo.** `paint_frame_area` pinta un `ScreenSnapshot`
   desplazado y recortado dentro de un `Rect`. `paint_frame` (pantalla completa)
   pasa a ser un caso especial. El borde de cada panel y el título (índice,
   foco, estado del detector, layout) se dibujan después del snapshot.
3. **Geometría pura y con límites.** `compute_layout` reparte celdas enteras,
   sin solapes, con cinco modos. Cada panel recibe un `resize` al tamaño útil
   de su rect (`ancho-2`, `alto-2`, mínimo 1) cuando cambia. El resize sigue
   siendo el caso crítico: se propaga al PTY del daemon. El emulador local no
   se achica: mantiene una grilla amplia y el panel solo recorta (ver 9).
4. **Prefijo configurable en la invocación.** `Ctrl+B` por defecto;
   `Prefix::parse` acepta `ctrl-b`, `ctrl+a`, `alt-x`. Con el prefijo armado:
   Espacio/Enter cicla layout, `n`/`↓`/`→` y `p`/`↑`/`←` cambian foco, `0..9`
   elige panel, `d` desadjunta, `q`/`Esc` sale. Fuera del prefijo,
   `Ctrl+Shift+Q` desadjunta igual que en el visor simple; el resto va al panel
   con foco. El prefijo se repite para enviarlo literalmente al PTY.
5. **Mouse.** Clic izquierdo sobre un panel cambia el foco. Clic fuera de todos
   los paneles y el resto de eventos de mouse se traducen a secuencias ANSI y
   van al panel con foco, igual que en `attach_view`.
6. **Sin workspaces todavía.** Los grupos de paneles/tabs quedan para el
   siguiente incremento. `MuxState` ya separa la lista de paneles del layout,
   así que agruparlos no cambia el bucle de I/O.
7. **Scrollback por panel acotado.** Cada emulador usa el mismo límite de
   10.000 líneas; no se crean buffers ilimitados por panel oculto (una de las
   quejas recurrentes sobre Orca).
8. **Foco también es un evento del PTY.** Cambiar de panel envía `\x1b[O` al
   panel que pierde el foco y `\x1b[I` al que lo gana, pero solo si el hijo
   pidió el modo 1004. Si el hijo habilita 1004 después del attach, se envía
   el estado inicial en cuanto aparece en el stream. Sin esto, un TUI como
   OpenCode sigue creyendo que está desenfocado: muestra cursor pero ignora
   las teclas. Un `FocusLost` espurio de crossterm no deja al hijo congelado:
   cualquier tecla, clic o paste vuelve a enviar `\x1b[I` al panel con foco.
   Los eventos de mouse se traducen a coordenadas relativas al panel antes de
   enviarse al PTY.
9. **Emulador y PTY comparten geometría; el panel muestra un viewport.**
   El control connection lee `cols`/`rows` de `session.list` antes del attach y
   el emulador arranca con ese tamaño, para decodificar el snapshot inicial con
   la geometría que lo produjo. En el primer frame, y en cada cambio de layout,
   se redimensionan juntos el PTY y el emulador local. Decodificar un redraw de
   89 columnas con una grilla de 204 deforma los `2K`, los wraps y los saltos
   de línea: esa era la deformación del texto, no el recorte. El panel pinta
   solo el área viva (`paint_frame_area_viewport`) con desplazamiento que sigue
   al cursor; la celda vieja se limpia en cada frame. Solo una sesión `Closed`
   conserva su grilla original y su último frame.
10. **El PTY sigue el tamaño del panel, con piso.** `pty_size` usa el rect útil
    del panel con mínimo 40x24 y tope en la terminal. Forzar 80 columnas en un
    panel de 39 mostraba media pantalla y escondía lo que se escribía; dejar que
    el hijo vuelva a dibujar en el ancho real del panel evita el desplazamiento.
    Para paneles realmente angostos (4 paneles) el piso mantiene un TUI usable y
    el viewport hace scroll horizontal. **`Done` no es proceso terminado**: es
    el estado "idle esperando input" del detector, así que esas sesiones sí
    reciben `resize`. Solo `Closed` conserva su último frame sin tocarlo.

## Tests

- `harpe-tui/tests/mux.rs`: ciclo de layouts, cobertura sin solapes, `main-*`
  y `tiled`, prefijo armado/desarmado, foco con clamp, click → panel y dígitos.
- `harpe-client/src/render.rs`: `paint_frame_area` desplaza, recorta y deja
  intactas las celdas fuera del panel; `paint_frame_area_viewport` limita al PTY
  vivo, limpia el área y soporta desplazamiento; `viewport_cursor` da la
  posición relativa del cursor.
- El emulador local se redimensiona con el PTY (`pane.emu.resize`), salvo en
  `Closed`; sin eso, un redraw de 89 columnas se decodifica con 204 y el texto
  se deforma.
- `harpe-tui/src/mux_run.rs`: `pty_size` sigue el panel con piso 40x24 y tope en
  la terminal; `viewport_offset` sigue al cursor sin pasarse del PTY;
  `should_resize` cubre que `Done` sí se redimensiona y `Closed` no.

## Verificación (Windows, 2026-11-26)

- `cargo test --workspace -j 1`: 95 passed, 0 failed. El paralelismo por
  defecto en este Windows provoca `LNK1104` intermitente al enlazar varios
  binarios de test a la vez; con `-j 1` (o con un `CARGO_TARGET_DIR` aislado)
  es estable.
- `cargo clippy --workspace --all-targets -j 1 -- -D warnings`: exit 0; solo
  los dos warnings preexistentes del manifest.
- `cargo build --release -j 1`: exit 0 en un target aislado nuevo. Los builds
  en `target/release` y en targets aislados anteriores se bloquearon porque hay
  ventanas `harpe agents` y `harpe mux` abiertas (Windows no sobrescribe un
  ejecutable en uso); no se mataron procesos del usuario. Los scripts respetan
  `CARGO_TARGET_DIR` para usar los binarios recién compilados sin cerrar esas
  ventanas.
- `scripts\check.ps1 -NoBuild`: `CHECK OK` con el target aislado.
- `scripts\smoke.ps1`: `SMOKE OK` en pipe privado, incluido `harpe mux --help`.
- `scripts\soak.ps1`: prueba de 1 h **terminada con `SOAK OK`** sobre un pipe
  privado (6 agentes emitiendo `TICK_i`, muestreo cada minuto). Working set
  estable en 28 MB y `total_bytes` monótono hasta 226.352 en 3.600 s; sin
  desconexiones ni pérdidas.
- Bugs encontrados en las pruebas interactivas:
  - El panel con foco mostraba cursor pero OpenCode ignoraba las teclas. Causa:
    el cambio interno de foco no generaba `\x1b[I`/`\x1b[O`. Corregido según la
    decisión 8.
  - La sesión derecha (`c92fb6df`, estado `Done`, 79x37) se desfiguraba al
    entrar al mux: se refloweaba su snapshot a media pantalla. Corregido según
    la decisión 9: el emulador mantiene la grilla original y el panel recorta.
  - Con dos sesiones nuevas el PTY quedó en 204x47 (ancho de la terminal) y el
    panel mostraba solo la mitad: logo a la derecha, mucho negro y texto escrito
    fuera del recorte. Causas: el piso de 80 columnas forzaba un PTY más ancho
    que el panel y `Done` se trataba como sesión terminada, así que no se
    redimensionaba. Corregido según las decisiones 9 y 10.
  - Con el binario nuevo el título mostró `89x41` (PTY = panel) pero el texto
    seguía deformado: el emulador local seguía decodificando con 204 columnas.
    Corregido redimensionando emulador y PTY juntos; cubierto por
    `el_emulador_debe_seguir_el_ancho_del_redraw`.
  - Con el panel derecho enfocado (borde celeste) OpenCode seguía congelado y
    el cursor no parpadeaba. Una sonda sobre el pipe confirmó que el PTY sí
    respondía a `ESC [ I` y a una tecla, así que el fallo estaba en el estado
    de foco del mux. Corregido según la decisión 8.
  - Lo escrito en el panel derecho aparecía recién cuando se escribía en el
    izquierdo. Causa: el deadline compartido de 8 ms se agotaba en el primer
    panel inactivo y el segundo nunca se sondeaba. Corregido con un slice por
    panel (`pane_timeout`), cubierto por test.
  - Prueba interactiva completa en dos paneles OpenCode con el target aislado
    (26/11/2026): prompt, `Esc`, flechas, pegado, resize, cambio de foco por clic
    y por prefijo, y `Ctrl+Shift+Q`. Escritura en vivo en ambos paneles; sin
    deformación ni desplazamiento del texto. OK.

## Uso

```powershell
.\scripts\mux.ps1                         # todos los sessions vivos
.\scripts\mux.ps1 -Ids <id1> <id2>        # solo esos paneles
.\scripts\mux.ps1 -Layout tiled -Prefix ctrl-a
```

Dentro: `Ctrl+B` entonces `Espacio` (layout), `n`/`p` (foco), `0..9` (panel),
`d` (salir), `q` (salir). `Ctrl+Shift+Q` desadjunta desde cualquier panel.
