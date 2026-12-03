# 0133 — Capacidades por panel

Fecha: 2026-12-03
Estado: implementado; verificado y commiteado en `7d868db`

## Contexto

El mux conoce dos tipos de información sobre un panel que no se ven juntos: los
modos que el runtime reporta (bracketed paste, mouse, foco, pantalla alterna,
cursor de aplicación) y las convenciones que Harpe tiene verificadas para un
agente (instrucciones, skills, prompt inicial). Cuando algo no funcionaba no era
evidente si el panel no lo soportaba, si faltaba un token o si el agente estaba
en el camino manual.

Hacía falta una vista de sólo lectura que separara esos orígenes y no inventara:
un dato de runtime no es una convención verificada y una convención desconocida
no es un «no».

## Decisión

1. **Módulo puro:** `capabilities.rs` define
   `Source { Runtime, Verified, Unverified, Manual, Command, Detector, Mux }`,
   `Row { capability, value, source }`, `detect_agent`, `profile`, `rows`,
   `header` y `render`. Sus textos son `runtime`, `verificado`,
   `sin verificar`, `manual`, `comando`, `detector` y `mux`.
2. **Detección del agente:** `detect_agent(command)` busca el primer basename
   conocido (`opencode`, `claude`, `codex`) saltando flags, rutas y valores de
   opciones. Reconoce `cmd /c opencode`, `npx opencode`, `bash -lc claude` y
   `.exe`; `opencode --model sonnet` no devuelve `sonnet`; `cmd.exe /k` o vacío
   dan `?`.
3. **Filas:** agente, estado, pegado (bracketed paste), mouse (click/drag/
   motion agregados), foco, pantalla alterna, cursor de aplicación, instrucciones,
   skills, prompt inicial, permisos, delegado, worktree y token. Cada fila lleva
   su fuente textual.
4. **Sin duplicar convenciones:** instrucciones salen de
   `harpe_instructions::resolve_target(agent, None)` y skills de
   `harpe_skills::resolve_root(agent, None)`; `Ok` se muestra como `verificado`
   con la ruta y `Err` como `manual` o `sin verificar`. Sólo OpenCode queda
   verificado (`AGENTS.md`, `.opencode/skills` y `--prompt`); Claude y Codex
   quedan manuales y no reciben la etiqueta `verificado`.
5. **Desconocido es `?`, nunca `no`:** `modes: None` produce `?` en las filas de
   runtime; un agente no detectado produce `?` en agente e instrucciones, en vez
   de afirmar que no soporta algo.
6. **Entrada:** `Prefijo+K` sobre el panel enfocado del tab activo, sólo sin otro
   overlay abierto. `Esc`/`q` cierra, `r` relee `pane.snapshot.modes` y `j`/`k`
   no hacen nada. Sin panel o panel muerto avisa `sin panel`, sin pánico.
7. **UI:** título `capacidades · <label>`; cabecera
   `estado: Done · delegado: no · worktree: —`; filas como
   `agente · opencode · detector`,
   `instrucciones · AGENTS.md · verificado`,
   `skills · .opencode/skills · verificado`,
   `prompt inicial · --prompt · verificado` y
   `token · no aplica · mux` (o `presente`/`ausente`); pie
   `r refresca · Esc/q cierra`. La ayuda suma `K capacidades`.
8. **Sin CLI ni protocolo:** los modos viven en el pane adjunto; no hay
   `harpe agents --capabilities`, que exigiría protocolo y queda como pieza
   aparte.

## Alcance explícito

- Una tecla nueva (`K`); sin `--json`, dependencias ni cambios de protocolo.
- Sólo el panel enfocado del tab activo: un tab sin pane adjunto no tiene modos.
- Sin detección de modelo ni versión, sin acciones sobre los modos y sin caché ni
  persistencia.
- La vista es de sólo lectura: no escribe, no lanza ni cambia el panel.

## Tests

- `crates/harpe-tui/src/capabilities.rs`, unitarios 6/6: detección de agente,
  `?` ante modos desconocidos, filas de runtime, convenciones verificadas de
  OpenCode frente a manuales, cabecera/estado y render alineado.
- `crates/harpe-tui/tests/capabilities.rs` NUEVO, 5/5: OpenCode verificado,
  `cmd.exe /k` con `?` y sin filas `verificado`, delegado con token, `sin panel`
  y la tecla sin abrir sobre otro overlay.
- La lib de `harpe-tui` pasa a 100/100 y `keys_cli` sigue en 3/3.
- `verify-all` pasa de 122 a 123 targets y queda en verde.

## Verificación (Windows, 2026-12-03)

- PTY real: OpenCode muestra las filas verificadas; `cmd.exe /k` muestra
  `agente ?` y ninguna fila `verificado`; un delegado con token muestra
  `worktree` y `token presente`; a 80 columnas la tabla queda alineada; `K` con
  el picker abierto no abre.
- El cambio de modos con `r`, el caso `sin panel` y la regresión de los otros
  atajos quedaron cubiertos por tests y código.
- `verify-all` 123/123; `fmt`, `clippy -D warnings` y `build --release` en verde.

## Consecuencias

- Un panel dice qué soporta y de dónde sale cada dato, sin confundir runtime con
  convención verificada.
- Claude y Codex muestran su camino manual en vez de una etiqueta que no
  corresponde; un desconocido dice `?` y no `no`.
- La tabla no duplica las convenciones: las lee de las mismas funciones que usan
  instrucciones y skills, así que no se desincroniza.
- `r` permite ver un cambio de modo sin salir del overlay; no hay acciones ni
  caché que puedan mentir.
- Una vista por CLI para `harpe agents` necesitaría protocolo y queda fuera de
  esta pieza.
