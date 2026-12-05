# Harpe 1.0 — propuesta de producto

Fecha: 2026-12-04. Estado: **aprobado**; fase 0.3 completa. Base: `9c408be`,
0.2.0 con 34 piezas y 145 targets; el shell web local agrega dos piezas y dos
targets (36 piezas, 147 targets).

## Punto de partida

Harpe hoy es un motor local en Rust con TUI: PTY, daemon, mux, estados de agente, bandeja, cola, fan-out, diff/anotaciones, recibos, RDD (freeze/acuse), proveedores declarados y routing por rol. Es fuerte en el **ciclo ODD/RDD** y en la evidencia local; es débil en la **superficie**: no tiene navegador, bots con conectores, workflow configurable, web/móvil ni distribución.

Las referencias que pidió el dueño:

- **Orca**: IDE de escritorio, worktrees, un navegador por worktree con Design Mode, bots con conectores, diff review, terminal, SSH/remoto, móvil, CLI.
- **T3 Code**: control plane para agentes, desktop/web/móvil, threads, worktrees, permisos, navegador integrado con acceso del agente, terminal, subagentes, workflows durables, MCP/skills, remoto, secretos, uso/costos.
- **Herdr**: multiplexor de terminal, paneles, estados/detección, sidebar, notificaciones, restauración, replay, handoff, remote, plugins/marketplace, API por socket.
- **Gentle-AI**: ODD/RDD, Engram, delegación por motivo, estado determinista, doctor, 17 agentes.

La conclusión incómoda: **no se puede ganar copiando el conjunto**. Orca y T3 tienen equipos, ecosistema y años de superficie. Harpe puede ganar en una cuña: **local-first, ODD/RDD y verificación web**, con workflow configurable y modelos locales, sin nube obligatoria.

## FODA

### Fortalezas

- Motor determinista y auditable: workflow, tareas, recibos, RDD, routing, sin modelo.
- Local-first real: un binario, daemon, archivos planos, guard, sin telemetría ni cuenta.
- PTY/agente-agnóstico y Windows nativo; 145 tests y verificación PTY.
- Evidencia congelada por candidato y acuse humano; es la pieza que Orca/T3 no tienen igual.
- Proveedores locales declarados y roles worker/reviewer; base para modelos locales.
- Código propio y chico, sin deuda de UI.

### Oportunidades

- **Modelos locales y privacidad**: equipos que no quieren mandar código a la nube.
- **Verificación web con evidencia**: un agente navega, prueba y deja captura/checks; Harpe lo muestra y lo ata al diff.
- **Workflows configurables**: cada equipo define sus etapas, roles y gates, con ODD/RDD como default.
- **Bots con rol** (planner, implementer, reviewer, browser-tester) sobre el motor existente.
- **Windows/corporativo**: instalación portable, sin admin, sin servicios.
- **Capa de evidencia sobre Orca/T3/Herdr**: integrarse en vez de reemplazar todo.

### Debilidades

- Sólo TUI; no hay web, móvil, navegador ni GUI.
- No hay bots con conectores (Slack/GitHub/Linear), ni chat nativo.
- Workflow fijo, no configurable por el usuario.
- Sin remoto, multi-repo, PR/issues, secretos, uso/costos.
- Sin instalador, firma, auto-update ni ecosistema de plugins.
- Un solo mantenedor frente a equipos financiados; superficie enorme.

### Amenazas

- Orca/T3/Herdr avanzan más rápido y ya tienen la superficie.
- El navegador y los conectores traen seguridad, permisos y dependencias pesadas.
- Los agentes (Claude/Codex) mejoran su propia UI y reducen la necesidad del cockpit.
- La distribución y la confianza (firma, SmartScreen) son un trabajo aparte.
- Scope creep: "lo mejor de todo" sin una cuña se convierte en un clon incompleto.

## Posicionamiento propuesto

> **Harpe es el workspace local-first para agentes: terminal, navegador y bots con flujo ODD/RDD y evidencia, configurable, con modelos locales y sin nube obligatoria.**

No es "otro Orca": es el lugar donde el trabajo se **verifica** y se **recorre como flujo**, con la opción de correr 100% local. La superficie (web/escritorio) es un medio, no la identidad.

## Decisiones de arquitectura propuestas

1. **Shell web local, no reescritura nativa primero.** `harpe serve` expone una UI web en localhost con token; el binario Rust sigue siendo el motor. Terminal con xterm.js sobre WebSocket al PTY existente. Un envoltorio Tauri puede venir después para una ventana de escritorio; no se empieza por ahí.
2. **Navegador de verificación.** Perfil dedicado de Chrome/Edge con CDP (o Playwright como sidecar) para navegar, capturar consola/red/selectores y screenshots. La UI muestra el navegador y los checks; el agente recibe una herramienta/MCP. Harpe no llama al modelo.
3. **Bots = perfiles de agente con rol.** Nombre, rol, proveedor/modelo, worktree, memoria y agenda; por ahora local, sin conectores. Un bot es una sesión + rol + workflow, no un modelo nuevo.
4. **Workflow configurable.** Un archivo (`harpe.json` o `.harpe/workflow.json`) declara etapas, roles, gates y acciones; ODD/RDD son el default. El motor sigue siendo determinista y sin modelo.
5. **Modelos locales de primera clase.** Proveedores v2 con roles, detección de Ollama/LM Studio/llama.cpp y configuración en la UI; sin nube obligatoria.
6. **Remoto/móvil después.** La UI web ya se puede abrir en LAN; auth/TLS/SSH y cliente móvil son una fase con segunda máquina.
7. **Distribución.** Un exe con la UI embebida; zip/checksums ahora, instalador/firma/auto-update en 1.0; Tauri si hace falta una ventana nativa.

## Los cuatro pilares

La herramienta es una sola, pero se construye por pilares. La terminal es la base; el flujo y la evidencia son la cuña; el navegador y los bots son las herramientas que la diferencian.

1. **Terminal.** xterm.js sobre el PTY existente, con scrollback, selección, resize y mouse. Encima: **comandos guardados** (snippets con variables), historial y acciones por panel. No se promete el modelo de "bloques" de Warp en 1.0: primero snippets e historial; bloques sólo si se valida que aportan.
2. **Workflow configurable.** Un archivo por proyecto declara etapas, roles, gates y acciones; ODD/RDD son el default. El motor sigue siendo determinista y sin modelo. La UI permite ver y editar el flujo, no ejecutarlo solo.
3. **Bots con rol.** Perfiles con nombre, rol (planner, implementer, reviewer, browser-tester), proveedor/modelo, worktree, memoria y agenda. Primero locales; conectores (Slack/GitHub/Linear) después. Un bot es una sesión + rol + workflow, no un modelo nuevo.
4. **Verificación web.** Perfil dedicado de Chrome/Edge por CDP, con navegación, consola, red, selectores y screenshots. Un bot browser-tester lo usa; la evidencia queda atada al candidato. Harpe no llama al modelo.

## Configuración: una interfaz, varios archivos

"No configurar todo en un solo JSON gigante" es una decisión, no una carencia. La UI de configuración edita archivos por dominio, todos locales al proyecto:

- `.harpe/profile.json` (flujo, ya existe), `.harpe/providers.json` (proveedores y roles), `.harpe/review.json` y `.harpe/checks.json` (revisión), `.harpe/mux-layout.json` (layout).
- Nuevos: `.harpe/workflow.json` (etapas/gates), `.harpe/bots.json` (perfiles), `.harpe/commands.json` (snippets).
- La UI muestra secciones y guarda con el guard, backup y escritura atómica; sin configuración global ni secretos. Un `harpe config` read-only puede validar y explicar lo mismo desde la CLI.
- Todo archivo nuevo es opcional y tiene default; un archivo inválido se informa, no rompe el arranque.

## Roadmap propuesto (0.3 → 1.0)

| Versión | Foco | Primera pieza | Criterio de salida |
|---|---|---|---|
| 0.3 | **Shell web read-only** | **Completa:** 0.3a `harpe serve`/token/`/api/state`/página (146) y 0.3b diff, bandeja, routing y pulido (147) | Abre en el navegador, no escribe, sin JS framework; tests HTTP |
| 0.4 | **Terminal web + comandos** | xterm.js + WebSocket al PTY; snippets e historial; editar proveedores/modelos locales | Se trabaja en un panel desde el navegador; snippets se guardan y ejecutan |
| 0.5 | **Centro de configuración + bots** | Secciones para workflow, bots/roles y comandos; `workflow.json`/`bots.json`; ODD/RDD default | Un planner/reviewer local corre su rol; el flujo se edita desde la UI |
| 0.6 | **Verificación web** | Perfil Chrome/Edge + CDP; consola/red/selector/screenshot; herramienta para el bot browser-tester | Un bot navega y verifica una página; la evidencia queda en el cockpit |
| 0.7 | **Remoto/móvil** | Auth/TLS/SSH, host/cliente, UI móvil | Otra máquina se conecta y trabaja |
| 1.0 | **Distribución y confianza** | Instalador firmado, auto-update, soak, auditoría | Windows primero; mac/Linux verificados |

## Puertas y honestidad

- Cada fase necesita un demo real y tests; no se promete una fase sin verificación.
- El navegador y los conectores agregan dependencias y riesgos; se deciden por separado.
- La cuña es local-first + ODD/RDD + verificación; si una feature no fortalece eso, no entra por paridad.
- El esfuerzo es de **meses**, no de slices; Orca/T3 tienen equipos. El roadmap debe recortarse a la cuña, no copiar todo.

## Decisiones que dependen del dueño

1. **Shell**: UI web local (elegida); Tauri queda como envoltorio posterior.
2. **Navegador**: CDP nativo (sin dependencias) o Playwright (más simple, más peso).
3. **Bots**: roles locales primero, o conectores (Slack/GitHub/Linear) desde el inicio.
4. **Remoto**: SSH o TLS, y qué segunda máquina.
5. **Distribución**: zip portable ahora, instalador/firma en 1.0.
6. **Orden**: terminal primero (0.4) y configuración/bots (0.5), o navegador antes (0.6). La propuesta pone la terminal y la configuración antes porque son el uso diario; el navegador necesita un bot que lo maneje.

## Primer slice (hecho)

`harpe serve`: servidor HTTP local con token, una página HTML embebida y
`/api/state` con sesiones, layout, estado, flujo y acuse. Sin terminal web, sin
navegador, sin escritura. Se implementó como 0.3a con `axum` y 6 tests de
integración; `docs/decisions/0155`. 0.3b sumó diff resumido, bandeja con edad y
routing (`docs/decisions/0156`, 147): la fase queda completa y lo siguiente es
**0.4**, terminal web con xterm.js y comandos guardados.
