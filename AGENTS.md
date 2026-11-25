# AGENTS.md — Harpe

Terminal multiplexor nativo en Rust para supervisar agentes de código en paralelo.
Licencia MIT OR Apache-2.0.

## Contexto completo

El documento base del proyecto está en D:\test\spike1-v2\AGENTS.md (borrador v0.1,
25 de noviembre de 2026). Leelo completo antes de proponer cambios de arquitectura.

## Decisiones tomadas (no volver a discutir)

- Motor de emulación: lacritty_terminal 0.26.0 como dependencia, sin fork.
- PTY: portable-pty 0.9.0.
- IPC local: named pipe en Windows (\\.\pipe\harpe), Unix socket en macOS/Linux.
- Async: 	okio.
- UI: atatui + crossterm.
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

Fase 0 completada en Windows:
- Prueba 1 (emulación): alacritty_terminal elegido; prototipo interactivo verificado.
- Prueba 2 (servidor persistente): reconexión <1 s; PTY vivos al matar el cliente.
- Prueba 3 (detector de estado): heurísticas configurables; 100% in-sample.
- Prueba 6 (hooks): OpenCode V1 y V2 cubiertos; Claude Code y Codex pendientes.

Siguiente: implementar harpe-emulator y harpe-pty portando el código de spike1-v2,
luego harpe-server, luego harpe-tui (MVP fase 1).
