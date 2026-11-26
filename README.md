# Harpe

Terminal multiplexor nativo en Rust para supervisar agentes de código en paralelo.

Harpe combina lo mejor de Herdr (persistencia, SSH, binario chico), Orca (worktrees,
review de diffs), T3 Code (UX pulida, hilos tipo inbox) y Warp (bloques de comando
y salida, vista de agentes), con un flujo de trabajo propio nativo de la terminal.

## Estado

Fase 0 cerrada en Windows salvo la prueba de resistencia de 1 h y la captura
independiente del detector. El attach interactivo con OpenCode ya quedó
verificado (prompt, Esc, flechas, pegado, resize, foco, clic y Ctrl+Shift+Q).
Seguimos con el MVP fase 1. No apto para uso en producción.

## Inicio rápido (Windows)

En una terminal, iniciar el daemon; en otra, crear una sesión y adjuntar:

```powershell
.\target\release\harped.exe serve
.\target\release\harped.exe new -- cmd.exe /c opencode
.\target\release\harpe.exe server attach <id>
```

`Ctrl+Shift+Q` desadjunta y deja la sesión viva en el daemon. Para ver el
detalle de decisiones de arquitectura, ver `docs/decisions/`.

## Licencia

MIT OR Apache-2.0 — ver LICENSE-MIT y LICENSE-APACHE.
