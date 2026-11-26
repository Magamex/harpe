# 0011 — Pestañas y workspaces en el cliente del multiplexor

Fecha: 2026-11-26
Estado: aceptado (implementado; verificación interactiva pendiente)

## Contexto

El slice anterior dejó `harpe mux` con paneles, layouts y prefijo, pero con un
único grupo: todas las sesiones vivas competían por el mismo rectángulo. El
documento base pide pestañas y workspaces con control por prefijo y recursos
acotados. La pregunta de arquitectura era si esos objetos debían vivir en el
daemon (con API y persistencia) o solo en el cliente.

Se eligió **el cliente**, sin cambiar el protocolo ni el modelo de sesiones
planas del daemon. Esto mantiene el alcance del slice: agrupar, navegar y no
multiplicar conexiones.

## Decisión

1. **El árbol vive en `harpe-tui`.** `Workspaces → Workspace → Tab → MuxState`.
   Cada tab conserva su lista de paneles, foco y layout; el daemon solo conoce
   sesiones. No hay persistencia en disco ni objetos nuevos en JSON-RPC.
2. **Poblado por CLI.** `harpe mux --tab '[workspace/][name:]id1,id2'`
   (repetible). Ejemplo:
   `harpe mux --tab 'proyecto/repo:aaa,bbb' --tab 'proyecto/tests:ccc' --tab 'otro/dd:eee'`.
   Sin `--tab`, los ids sueltos (o todas las sesiones vivas) forman un solo tab
   llamado `tab1` en `workspace1`, como antes. Mezclar `--tab` con ids sueltos
   es un error. El TUI no crea ni mata sesiones en este slice. En el script de
   PowerShell el equivalente es un array: `-Tab 'a:aaa','b:bbb'` (no se puede
   repetir `-Tab` en PowerShell 5.1).
3. **Navegación por prefijo y mouse.** Con `Ctrl+B` armado: `t`/`T` cambia de
   pestaña (con wrap), `w`/`W` de workspace (con wrap). Se respetan los atajos
   anteriores: Espacio cicla layout, `n`/`p` y flechas mueven el foco del tab
   activo, `0..9` elige panel, `d`/`q` salen. Un clic en la barra superior
   selecciona la pestaña visible; un clic en el cuerpo va al panel. El prefijo
   se repite para enviarlo al PTY.
4. **Barra superior de una fila.** Muestra las pestañas del workspace activo
   (`*1 repo`, ` 2 tests`) y un indicador ` ws 1/2 ` a la derecha. Los paneles
   usan `area.height - 1`; la primera fila se limpia en cada frame. Las
   posiciones clicables se calculan con las mismas `tab_ranges` que el render,
   para que el hit-testing no se desalinee con el texto dibujado.
5. **Solo el tab activo está adjunto.** Al cambiar de tab o workspace se envía
   el frame `detach` a cada conexión anterior, se cierran y se abren las del
   tab nuevo. Los tabs ocultos no guardan `Client`, `Emulator` ni scrollback:
   un máximo de N tabs no multiplica los 10.000 líneas por panel ni los
   subscribers del daemon. El historial sigue disponible en el daemon: el
   `session.attach` del retorno reapunta al offset actual y entrega el
   snapshot inicial.
6. **El foco se reafirma al readjuntar.** Después de conectar el tab nuevo se
   envía `\x1b[I` al panel enfocado si la terminal tiene foco; si no, no se
   reclama foco. El evento de mode 1004 que llegue más tarde vuelve a enviar el
   estado, igual que en el slice anterior. Así un TUI como OpenCode acepta
   teclas justo después de `Prefijo+t`.
7. **El resize sigue siendo por panel visible.** El tab que vuelve recibe el
   tamaño de su rect en el primer frame; no se redimensionan PTYs ocultos.
   `Done` se redimensiona y `Closed` conserva su último frame (decisión 10).

## Tests

- `harpe-tui/tests/tabs.rs`: parseo de `--tab` (defaults, nombre y workspace,
  ids vacíos rechazados), agrupación con wrap de tabs y workspaces, foco/layout
  independientes por tab, hit-testing de la barra y atajos de prefijo (`t/T`,
  `w/W`).
- `harpe-tui/src/mux_run.rs`: `body_area` reserva exactamente la primera fila,
  incluido el caso de terminal de una sola fila.
- `cargo test --workspace -j 1`: 104 passed, 0 failed.
- `cargo clippy --workspace --all-targets -- -D warnings`: exit 0 (solo los dos
  warnings preexistentes del manifest).
- `cargo fmt --all -- --check`: limpio.

## Verificación (Windows, 2026-11-26)

- `cargo build --release -j 1`: exit 0 en `CARGO_TARGET_DIR` aislado. No se
  cerraron las ventanas del usuario ni se tocó `target/release`.
- `scripts\smoke.ps1`: `SMOKE OK` en pipe privado, incluido `harpe mux --help`
  con el flag `--tab` nuevo.
- `scripts\check.ps1 -NoBuild`: `CHECK OK` con el target aislado.

## Verificación pendiente

- `scripts\mux.ps1 -Tab 'ws1/repo:<id>,<id>','ws2/tests:<id>'` con dos
  workspaces y OpenCode real:
  cambiar de tab y de workspace con prefijo y con clic, escribir, pegar,
  redimensionar, mantener foco, verificar que el tab oculto no siga emitiendo
  output en la terminal y que `Ctrl+Shift+Q` desadjunte desde cualquier tab.

## Consecuencias

- La API del daemon no cambia; el slice siguiente (binario único y CI) no
  necesita migrar datos de pestañas.
- Los ids pueden repetirse en dos tabs; cada tab tendrá su propia conexión si
  está activo. No se validó aún ese caso, pero el modelo lo permite porque
  agrupa por id sin imponer unicidad.
- La barra fija consume una fila incluso con un solo tab; es el costo de que la
  navegación sea visible y clicable.
