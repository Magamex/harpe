# 0044 — Prueba 6 cerrada: hooks verificados con prueba mínima por agente

Fecha: 2026-11-28
Estado: implementado; verificado y commiteado en `3a58ade`

## Contexto

La Prueba 6 del documento base pedía una tabla verificada con la documentación
y una prueba mínima por agente. Harpe hasta ahora sólo tenía el traductor de
eventos de OpenCode V1/V2 en `harpe-detector/src/plugin_events.rs`; los docs
`0020` y `0022` trataban a Claude Code y Codex como agentes documentados pero
no verificados, y no existía ningún `harpe hook*`, generador de hooks ni
configuración de hooks de producto.

La documentación oficial confirma que ambos agentes tienen hooks de proyecto:

- Claude Code lee `.claude/settings.local.json` con una sección `hooks` y
  publica el nombre del evento como `hook_event_name` en el JSON que entrega
  al comando por stdin (`https://code.claude.com/docs/en/hooks`).
- Codex CLI lee `.codex/hooks.json` y publica el mismo tipo de evento, con
  la particularidad de que los hooks del proyecto sólo se ejecutan si el
  proyecto es de confianza (`https://developers.openai.com/codex/hooks`).

El spike había observado esos eventos, pero sin una tabla declarada, sin
identificador de panel y sin comprobar el bloqueo de confianza de Codex. Aquí
se cierra esa brecha con una sonda reproducible, sin instalar paquetes ni
tocar la configuración global del usuario.

## Decisión

1. **Archivos locales y acotados.** La sonda escribe únicamente
   `.claude/settings.local.json` y `.codex/hooks.json` dentro de directorios
   aislados bajo `target/hooks-check/<stamp>/`. El archivo `hooks.json` de
   Codex se registra con una descripción fija (`Harpe Prueba 6 local probe`).
   No se instalan plugins, no se escribe `AGENTS.md`, no se modifica la
   configuración global y no se crea ningún panel del daemon.
2. **Grabador sin contenido.** `scripts/hooks-check/log-hook.ps1` lee el JSON
   de entrada y anexa sólo `timestamp`, `source`, `event`, `session_id`,
   `pane_id`, `status` y `reason` en un `events.jsonl` local. Nunca registra
   prompts, transcripciones, tokens, contenido de archivos ni secretos.
3. **Identificador de panel heredado.** La sonda fija `HARPE_PANE_ID` en el
   entorno del proceso (`probe-claude` y `probe-codex`) y comprueba que el
   grabador de cada agente lo recibe. La convención queda verificada; Harpe
   todavía no propaga esa variable al lanzar sus PTY, así que no se afirma
   que el daemon ya identifique paneles por hooks.
4. **Turno real mínimo.** Se ejecuta un turno no interactivo de cada agente:
   `claude -p 'Responde solo OK'` y `codex exec ... 'Responde solo OK'`. Las
   credenciales de este entorno no son válidas (Claude responde *Not logged
   in* y Codex devuelve 401), pero los hooks de ciclo de vida disparan igual:
   inicio, envío del prompt, request/respuesta del modelo y fin de sesión. No
   se finge ningún evento de modelo.
5. **Bloqueo de confianza comprobado.** Una segunda corrida de Codex en un
   `CODEX_HOME` sin confianza no dispara ni un solo hook. Para la corrida
   confiable se escribe `trust_level = "trusted"` en un `CODEX_HOME` aislado
   bajo `target/`, nunca en `~/.codex`. El lanzador nativo `codex.cmd` se
   invoca con `--dangerously-bypass-hook-trust` y con salida redirigida a
   archivos, porque el wrapper `codex.ps1` cambia de comportamiento cuando se
   canaliza a `Out-Null` y puede omitir los hooks del proyecto.
6. **Tabla declarada y fixtures versionados.** `hooks_table.json` declara
   `schema: harpe-hooks-probe/v1`, versión de cada agente, ruta de configuración,
   eventos `verified` (observados) y `documented_only` (configurados pero no
   observados en esta sonda). Los logs quedan en
   `crates/harpe-detector/fixtures/` y `crates/harpe-detector/tests/hooks_probe.rs`
   verifica forma, evento por evento y el bloqueo de confianza.

## Tabla verificada

| Agente | Versión | Config local | Eventos verificados | Sólo documentados |
|---|---|---|---|---|
| Claude Code | 2.1.332 (Claude Code) | `.claude/settings.local.json` | `SessionStart`, `InstructionsLoaded`, `UserPromptSubmit`, `SessionEnd` | `StopFailure`, `PreToolUse`, `PostToolUse`, `PermissionRequest`, `PreCompact`, `PostCompact` |
| Codex CLI | codex-cli 0.172.0 | `.codex/hooks.json` | `SessionStart`, `UserPromptSubmit`, `PreModelRequest`, `PostModelRequest`, `SessionEnd` | `PreToolUse`, `PostToolUse`, `PermissionRequest`, `PreCompact`, `PostCompact` |

`StopFailure` está configurado pero no aparece como verificado: un error local
de *Not logged in* no es un fallo de API, y no hay un fallo de proveedor
determinista en el arnés offline. Los hooks de herramienta y permiso quedan en
`sólo documentados` porque el turno mínimo con credenciales inválidas no llega
a ejecutar herramientas ni a pedir permisos; no se inventa una observación.

## Evidencia

Ejecutada el 2026-11-28 con `powershell -NoProfile -ExecutionPolicy Bypass
-File .\scripts\hooks-check.ps1`:

```
probing claude code...
probing codex (trusted project hooks)...
probing codex without hook trust...
claude (2.1.332 (Claude Code)): InstructionsLoaded, SessionEnd, SessionStart, UserPromptSubmit
codex (codex-cli 0.172.0): PostModelRequest, PreModelRequest, SessionEnd, SessionStart, UserPromptSubmit
codex without trust: sin eventos
HOOKS OK: tabla verificada con una prueba minima por agente
```

| Fixture | Registros | Uso |
|---|---|---|
| `hooks_claude.jsonl` | 4 | ciclo de vida de Claude; un solo `session_id` y `pane_id=probe-claude` |
| `hooks_codex.jsonl` | 27 | ciclo de vida de Codex con reintentos 401; un solo `session_id` y `pane_id=probe-codex` |
| `hooks_codex_untrusted.jsonl` | 0 | prueba de que el proyecto sin confianza no dispara hooks |
| `hooks_table.json` | 1 | tabla declarada con versiones, rutas y eventos |

`cargo test -p harpe-detector --test hooks_probe`: 7 tests en verde.

## Límites

- No se agrega soporte de hooks al producto: Harpe sigue sin comando
  `harpe hook*`, sin generador y sin instalación en `.claude/` o `.codex/`.
  Esta decisión sólo verifica la convención de cada agente.
- No se comprueban con turno real los hooks de herramienta, permiso,
  compactación ni `StopFailure`.
- No se verifica la propagación de `HARPE_PANE_ID` desde el daemon; la sonda
  demuestra que los agentes la heredan cuando el lanzador la pone.
- No hay llamadas a modelo propias, push, configuración global, telemetría ni
  cambios en el daemon o el protocolo; verificado y commiteado en `3a58ade`.
