# 0014 — Cerrar MVP: modo tmux puro y recursos por panel

Fecha: 2026-11-26
Estado: implementado; pendiente de revisión y verificación interactiva

## Contexto

El reporte FODA del usuario (`D:\test\spike1-v2\Agents.md`, 2.6 y 2.8) describe
como diferenciador la combinación de persistencia sólida, recursos acotados,
Gentle-AI integrado y modo tmux puro. El MVP fase 1 ya tenía persistencia,
binario único, estados del detector, tabs/workspaces, mouse y CI en tres
plataformas. Faltaban dos piezas para poder cerrarlo sin adelantar el flujo
propio de la sección 5:

1. Una forma de usar el multiplexor como terminal pura, sin que el estado del
   agente invada los títulos ni el picker.
2. Una medición de recursos por panel que no se limitara a
   `scrollback usado/límite`; los usuarios atribuían al terminal el crecimiento
   de memoria de MCP servers y otros hijos del agente.

Se eligió esta opción antes que worktrees, revisión o delegación: evita la
sobreingeniería advertida en el reporte y deja el flujo propio para el slice
siguiente, empezando por memoria en archivos.

## Decisión

1. **Flag `--plain` en `harpe mux`.** `harpe mux --plain` conserva paneles,
   foco, layouts, tabs, workspaces, mouse, resize y pegado, pero no muestra el
   icono de estado del agente en los títulos ni la columna de estado del picker.
   El modo normal sigue mostrando `*`, `+`, `!`, etc. El flag es de cliente: el
   daemon continúa publicando estados en `session.list` porque el attaching y
   la vista `agents` los necesitan.
2. **Resize desacoplado del detector.** La regla pasa de
   `state != "Closed"` a `alive != false`, con `None` (sin información) como
   "redimensionar". Así un `Done` sigue siendo un proceso vivo al que se le
   cambia el tamaño, y un proceso muerto conserva su último frame tanto en modo
   normal como en `--plain`. El flag no altera el contrato interactivo.
3. **Un sampler de procesos por daemon.** `harpe-server` arranca
   `resources::spawn_sampler` con el mismo canal de shutdown que el servidor.
   Cada segundo refresca una única vez el snapshot de procesos del sistema y
   guarda, por sesión, memoria, CPU y cantidad de hijos. `session.list` y
   `session.stats` sólo leen el último valor: nunca hacen trabajo de OS por
   petición del cliente. La primera lectura establece la línea base de CPU;
   el primer valor útil llega en el tick siguiente.
4. **El árbol es la unidad honesta.** Se toma el PID del child del PTY
   (`portable_pty::Child::process_id`) y se agregan todos sus descendientes
   alcanzables por `parent`. Se cuentan una sola vez (conjunto `visited`), se
   ignoran procesos que desaparecieron durante el muestreo, se descartan valores
   de CPU no finitos y la suma de memoria usa `saturating_add`. La CPU es una
   suma y puede superar 100% en multicore: se rotula, no se normaliza.
5. **Nuevos campos del protocolo.** `SessionInfo` y `SessionStats` incorporan
   `pid: Option<u32>` y `usage: ResourceUsage { memory_bytes, cpu_percent,
   children }`. Ambos campos son `#[serde(default)]` en `SessionInfo`, de modo
   que un cliente nuevo puede leer un daemon anterior sin fallar. No se agregó
   un método JSON-RPC nuevo.
6. **Panel de recursos por panel.** Cada título del mux lleva un resumen
   compacto `memoria · CPU% · Nhijo(s)p`, p. ej.
   `> opencode + · tiled · 80x24 90.0 MiB · 12% · 3p`. Está presente también en
   `--plain`: el modo puro quita conciencia de agente, no información operativa.
   La vista `harpe agents` muestra la misma medición en el panel de detalle,
   junto al PID y al scrollback usado/límite. `harpe server stats` la expone en
   JSON.
7. **Dependencia revisada.** Se agregó `sysinfo = "0.40"` en `harpe-server`
   (licencia MIT, confirmada en docs.rs y crates.io). No se agregaron
   dependencias GPL/AGPL ni telemetría: el sampler lee PIDs y contadores
   locales, no texto de prompts ni process command lines.

## Alcance explícito

- `--plain` no desactiva el detector en el daemon ni cambia el protocolo; sólo
  oculta su salida en el TUI del multiplexor.
- No hay configurable ni archivo de configuración: el modo se elige por flag
  CLI, igual que el prefijo o el layout.
- La medición es del árbol de procesos, no de un contenedor ni de un cgroup.
  En macOS/Linux los nombres de campos de `sysinfo` se mapean a los equivalentes
  del sistema; la CI cubre esas plataformas, pero la verificación interactiva
  local es Windows.
- No se agregó historial de recursos ni gráficas: el slice actual muestra el
  último valor muestreado. El flujo propio podrá decidir si necesita series.

## Tests

- `harpe-server/tests/resources.rs` (5 pruebas): agregación del árbol,
  exclusión de procesos ajenos, ciclos, saturación de memoria y compatibilidad
  de `SessionInfo` con daemons anteriores.
- `harpe-tui/tests/plain_mode.rs` (4 pruebas): títulos sin iconos de estado,
  conservación de foco/scroll/layout, ocultamiento del estado en el picker y
  formato compacto de recursos.
- `harpe-tui/tests/agents_dashboard.rs`: el detalle muestra memoria, CPU e
  hijos, y la fila conserva el PID muestreado.
- `harpe-tui/src/mux_run.rs`: el resize depende de `alive`, no del detector.
- `scripts/smoke.ps1`: verifica en un pipe privado que `session.list` expone
  `pid` y `usage`, que la memoria muestreada es mayor que cero y que
  `harpe mux --plain --help` funciona.
- `cargo test --workspace -j 1`: 127 passed, 0 failed.
- `cargo fmt --all -- --check`: limpio.
- `cargo clippy --workspace --all-targets -- -D warnings`: exit 0 (solo los dos
  warnings preexistentes del manifest).
- `cargo build --release -j 1`: exit 0. `scripts\smoke.ps1`: `SMOKE OK`.
  `scripts\check.ps1 -NoBuild`: `CHECK OK`.

## Verificación (Windows, 2026-11-26)

- `CARGO_TARGET_DIR` aislado en
  `C:\Users\mange\AppData\Local\Temp\opencode\harpe-verify-target-16`; no se
  cerraron ventanas del usuario ni se tocó `target/release`. El target 15
  quedó descartado por un exe bloqueado por el linker.
- `scripts\verify-mvp14.ps1` automatiza la comprobación interactiva sin tocar
  el daemon del pipe por defecto: crea su propio pipe, dos sesiones OpenCode,
  espera a que el sampler reporte memoria para ambas, abre `harpe mux` y luego
  `harpe mux --plain`, y apaga únicamente ese daemon privado.
- Falta la comprobación interactiva con OpenCode real: en modo normal y con
  `harpe mux --plain`, repetir prompt, `Esc`, flechas, pegado, resize, foco por
  clic y prefijo, y `Ctrl+Shift+Q`; confirmar que los títulos del modo puro no
  muestran `*`/`+`/`!`, que el resumen de recursos cambia entre paneles y que
  el picker sigue funcionando sin la columna de estado.
- Falta también la revisión humana antes de commitear.

## Consecuencias

- El protocolo JSON-RPC gana campos opcionales hacia atrás; los clientes
  antiguos ignoran `pid` y `usage` sin cambios.
- Cada panel paga una lectura por segundo de un snapshot global compartido, no
  una lectura por panel. El coste es constante respecto al número de sesiones.
- El modo puro hace que el mux deje de depender del detector para decidir
  resize, pero no reduce el trabajo del daemon: el detector sigue alimentando
  `harpe agents` y las notificaciones.
- El siguiente slice puede retomar el flujo propio de la sección 5 con esta
  base: sesiones persistentes, recursos por panel y una vista que se puede
  ocultar para trabajar como tmux.
