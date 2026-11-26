# AGENTS.md — Harpe

Terminal multiplexor nativo en Rust para supervisar agentes de código en paralelo.
Licencia MIT OR Apache-2.0.

## Contexto completo

El documento base del proyecto está en D:\test\spike1-v2\AGENTS.md (borrador v0.1,
25 de noviembre de 2026). Leelo completo antes de proponer cambios de arquitectura.

## Decisiones tomadas (no volver a discutir)

- Motor de emulación: alacritty_terminal 0.26.0 como dependencia, sin fork.
- PTY: portable-pty 0.9.0.
- IPC local: named pipe en Windows (\\.\pipe\harpe), Unix socket en macOS/Linux.
- Async: tokio.
- UI: ratatui + crossterm.
- Agente de primera clase: OpenCode (V2, v2.4.1). Claude Code y Codex: documentados,
  no verificados.
- Sin telemetría por defecto. Sin login obligatorio. Sin cuenta.

## Estructura del workspace

| Crate            | Responsabilidad                                      |
|------------------|------------------------------------------------------|
| harpe-emulator   | Envoltorio de alacritty_terminal; expone ScreenSnapshot |
| harpe-pty        | Lanzamiento de PTY con portable-pty; hilo lector     |
| harpe-detector   | Detector de estado de agente (heurísticas + eventos) |
| harpe-server     | Daemon: sesiones, pipe, protocolo JSON-RPC           |
| harpe-client     | Protocolo y visor adjunto; compartido por ambos binarios |
| harpe-tui        | Cliente TUI: render, input, adjuntar/desadjuntar     |

## Reglas de desarrollo

- Tests primero cuando hay comportamiento verificable.
- Revisión humana de todo cambio generado por IA.
- No agregar dependencias GPL ni AGPL.
- No tocar configuración global del usuario sin confirmación explícita.
- Registrar cada decisión de arquitectura en docs/decisions/.
- El código de spike1-v2 es referencia, no se copia tal cual: se reescribe
  con las convenciones del repo real.

## Fase actual

Los seis crates ya están implementados en el workspace (ver tabla). Hay dos
binarios: `harped` (daemon y CLI de control) y `harpe` (visor, replay y CLI de
control).

Fase 0 cerrada en Windows salvo dos ítems:
- Prueba 1 (emulación): alacritty_terminal elegido; prototipo interactivo verificado,
  incluido pegado y resize en el attach con OpenCode real (26/11/2026).
- Prueba 2 (servidor persistente): reconexión <1 s; PTY vivos al matar el cliente;
  attach interactivo verificado con prompt, Esc, flechas, pegado, resize, foco,
  clic y Ctrl+Shift+Q. Fix de framing cancel-safe en `docs/decisions/0008`.
- Prueba 3 (detector de estado): heurísticas configurables; 100% in-sample.
  Pendiente: captura independiente con PTY y eventos alineados.
- Prueba 6 (hooks): OpenCode V1 y V2 cubiertos; Claude Code y Codex pendientes.
- Pendiente: prueba de resistencia de 1 h (memoria, reconexión y cero pérdidas).

Siguiente: MVP fase 1. Convertir el visor de una sola sesión en un multiplexor
con paneles, pestañas y workspaces; atajos con prefijo, mouse y ciclo de layouts;
integrar el detector para estados y notificaciones; unificar en un solo binario
y agregar CI en Windows, macOS y Linux. El flujo propio de la sección 5 del
documento base queda para la fase 2.
