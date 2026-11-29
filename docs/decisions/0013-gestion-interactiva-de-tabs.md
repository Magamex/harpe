# 0013 — Gestión interactiva de tabs desde el multiplexor

Fecha: 2026-11-26
Estado: implementado; verificado interactivamente con OpenCode y commiteado en `70f4770`

## Contexto

El slice 0011 dejó tabs y workspaces, pero sólo se podían definir al arrancar
`harpe mux --tab ...`. Desde el TUI no había forma de crear un tab, agregarle
sesiones ni cerrarlo: la experiencia seguía pareciéndose a una terminal con
paneles. El usuario pidió explícitamente un botón `+` para crear tabs, poder
cerrarlos cuando quiera y elegir las sesiones que entran en cada tab.

La decisión anterior de que los tabs viven en el cliente se mantiene. El daemon
sigue con sesiones planas y no gana objetos ni métodos nuevos.

## Decisión

1. **El árbol es mutable en `harpe-tui`.** `Workspaces → Workspace → Tab` pasa
   de construirse una vez a poder agregar ids, crear tabs y cerrar el activo.
   Cada tab nuevo recibe un nombre generado (`tabN`) en el workspace activo;
   se elige el primer nombre libre para no repetir los que vinieron de `--tab`.
   El tab nuevo hereda el layout visible en ese momento.
   `add_ids_to_active_tab` ignora ids ya presentes y vacíos.
2. **Botones en la barra superior.** Se reservan 34 columnas a la derecha para
   los botones rotulados ` [+] nuevo ` y ` [x] cerrar ` (12 celdas clicables
   cada uno) y el indicador de workspace. `nuevo` abre el picker para crear un
   tab; `cerrar` cierra el tab activo. El hit-testing usa las mismas posiciones
   que el render, y los botones son exclusivos con el clic en una pestaña.
3. **Atajos de prefijo equivalentes.** Con `Ctrl+B` armado: `c` crea tab, `a`
   agrega sesiones al tab activo y `x` cierra el tab activo. `t/T`, `w/W`,
   `n/p`, `0..9`, Espacio, `d` y `q` conservan su significado. Repetir el
   prefijo sigue enviándolo al PTY.
4. **Picker de sesiones vivas.** Tanto `[+] nuevo` como `Prefijo+a` consultan
   `session.list` con una conexión de control separada y muestran sólo
   sesiones `alive`. `↑/↓` o `j/k` mueven el cursor, Espacio o clic alternan la
   selección, `Enter` confirma y `Esc` cancela. Sin selección explícita,
   `Enter` usa la fila del cursor. Se permite multi-selección; el orden
   devuelto es el de `session.list`, no el de selección. El picker es una capa
   pura (`picker.rs`): no habla con el daemon ni toca los emuladores.
5. **Cerrar es desadjuntar, no matar.** Al crear, agregar o cerrar se envía
   `detach` a las conexiones del tab visible y se vuelven a abrir las del tab
   resultante. El estado del agente y el scrollback siguen en el daemon. No se
   puede cerrar el último tab: siempre queda al menos un panel visible. Si se
   cierra el único tab de un workspace, ese workspace desaparece y el foco
   cae en el workspace vecino.
6. **El foco se reafirma igual que en 0011.** Después de cada readjunto se
   envía la secuencia de foco al panel enfocado si la terminal tiene foco. Los
   tabs ocultos siguen sin `Client`, `Emulator` ni buffers.
7. **Avisos breves en la barra.** `tab creado`, `N agregadas`, `sin sesiones`,
   `sin selección` y `queda un tab` aparecen en la zona del workspace durante
   4 segundos. No se agrega una fila nueva ni se quita espacio a los paneles.
8. **Sólo el clic izquierdo activa controles.** `is_primary_click` filtra los
   eventos antes de cualquier hit-testing: `Moved`, `Up`, scroll y clics
   derechos no cambian de tab, no enfocan otro panel ni tocan los botones.
   Esos eventos se reenvían al panel ya enfocado para conservar el scroll y el
   hover internos del child. El primer error de UX detectado en la revisión fue
   que pasar el mouse por encima disparaba pestañas, foco y cierre; esta regla
   lo corrige.

## Alcance explícito

- El TUI **no crea sesiones**: para que aparezca una opción nueva en el picker
  hay que crearla antes con `harpe server new` o `scripts\new.ps1`.
- No hay creación interactiva de workspaces; `[+] nuevo` siempre agrega el tab
  al workspace activo. Los workspaces se siguen definiendo por `--tab`.
- No hay persistencia de la estructura de tabs entre ejecuciones. Salir y
  volver a lanzar `harpe mux` reconstruye el árbol desde la CLI.
- No se agregó un botón para "mover" sesiones entre tabs: eso queda para el
  flujo propio de la sección 5 del documento base.

## Tests

- `harpe-tui/tests/tab_management.rs` (12 pruebas): creación y selección de
  tabs, herencia del layout, deduplicación al agregar ids, cierre con fallback
  a tab/workspace vecino, rechazo de cerrar el último tab, hit-testing de los
  botones rotulados, filtro de clic izquierdo, multi-selección/y cursor del
  picker, confirmación/cancelación por teclado, clic en filas y atajos de
  prefijo nuevos.
- `cargo test --workspace -j 1`: 117 passed, 0 failed.
- `cargo clippy --workspace --all-targets -- -D warnings`: exit 0 (solo los dos
  warnings preexistentes del manifest).
- `cargo fmt --all -- --check`: limpio.

## Verificación (Windows, 2026-11-26)

- `CARGO_TARGET_DIR` aislado; no se cerraron ventanas del usuario ni se tocó
  `target/release`. El directorio `harpe-verify-target-14` quedó con el binario
  ocupado, así que el release y el smoke finales se repitieron en
  `harpe-verify-target-15`.
- `cargo build --release -j 1`: exit 0. `scripts\smoke.ps1`: `SMOKE OK`.
  `scripts\check.ps1 -NoBuild`: `CHECK OK`. La prueba
  `only_a_left_press_activates_controls` cubre que hover, `Up`, scroll y clic
  derecho no activan controles; el botón ancho se cubre en
  `topbar_buttons_are_separate_from_tab_clicks`.
- Comprobación interactiva con OpenCode real: crear tab desde `[+] nuevo`,
  elegir varias sesiones, agregar sesiones con `Prefijo+a`, cerrar con `[x] cerrar`
  y con `Prefijo+x`, confirmar que pasar el mouse por encima no cambia nada, y
  repetir prompt/`Esc`/flechas/pegado/resize/foco/`Ctrl+Shift+Q` en los tabs
  recién creados. Verificado y commiteado en `70f4770`.

## Consecuencias

- No cambia el protocolo JSON-RPC ni el daemon; este slice es puramente de
  cliente y no necesita migración de datos.
- La estructura mutability vive en el proceso del TUI: si el cliente muere, los
  tabs se pierden pero las sesiones no.
- El siguiente slice (flujo propio de la sección 5) podrá reutilizar el picker
  como base para seleccionar agentes al crear un worktree o una tarea.
