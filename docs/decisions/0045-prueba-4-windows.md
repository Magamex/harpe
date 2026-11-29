# 0045 — Prueba 4 cerrada: tres agentes reales sobre ConPTY en Windows

Fecha: 2026-11-29
Estado: implementado; verificado y commiteado en `23a2cbc`

## Contexto

La Prueba 4 del documento base preguntaba si un agente real corre bien sobre
ConPTY y fijaba como criterio de éxito que los tres agentes principales
arrancaran, recibieran teclado y se redimensionaran. Harpe ya tenía el daemon
con `portable-pty` y la emulación con `alacritty_terminal`, pero la evidencia
interactiva reunida hasta ahora cubría sobre todo a OpenCode. Claude Code y
Codex estaban documentados y sus hooks verificados en `0044`, sin una prueba
común de ciclo de arranque, teclado y resize sobre la misma pipe privada.

Aquí se cierra esa brecha con una sonda reproducible que usa los tres binarios
reales instalados en el entorno. No se instala nada, no se toca la pipe por
defecto ni la configuración global, y no se necesitan credenciales de modelo:
arranque, teclado y resize ocurren antes del primer turno.

## Decisión

1. **Daemon privado y sesiones reales.** `scripts/windows-agents-check.ps1`
   arranca `harpe server serve` en una pipe única bajo `target/`, crea una
   sesión por agente con 100x30 y la cierra al terminar. Nunca usa
   `\\.\pipe\harpe`. Los lanzadores son los ejecutables del PATH; `codex.ps1`
   y `opencode.ps1` se descartan a propósito porque cambian de comportamiento
   al canalizarlos.
2. **Medición sin leyendo la TUI a ciegas.** La conexión de control consulta
   `session.list` y `session.stats`: pid, `alive`, columnas, filas y bytes de
   scrollback. El teclado se envía por una segunda conexión adjunta, igual que
   el visor real; la respuesta se mide como aumento de bytes tras esperar a que
   la salida quede en reposo. Claude y OpenCode reciben `y` + Enter; Codex
   recibe `HARPEPROBE42` porque su prompt no pide confirmación en el arranque.
3. **Resize antes del teclado.** El resize a 120x40 se aplica con el proceso
   vivo y se verifica en `session.list`. Así se evita el fallo observado en
   una sonda anterior, donde Claude terminaba antes del resize y el cambio
   parecía fallar por la terminal y no por el agente.
4. **Tabla acotada y sin libreta de apuntes.** El resultado es
   `crates/harpe-server/fixtures/windows_agents.json` con
   `schema: harpe-windows-agents/v1`, versión y comando de cada agente, y los
   números de arranque, resize y teclado. No cruzan prompts, transcripciones,
   tokens, rutas del proyecto ni contenido de pantalla. `probe_dir` apunta al
   directorio temporal bajo `target/` sólo para ubicar los logs del daemon.
5. **Contratos primero.** `crates/harpe-server/tests/windows_agents.rs`
   verifica que los tres agentes estén en la tabla, que arranquen vivos con
   salida, que se redimensionen vivos a 120x40 y que respondan al teclado con
   bytes mayores que el baseline en reposo. También exige que el JSON no
   contenga campos extra.

## Resultado verificado

| Agente | Versión | Arranque | Resize | Teclado (bytes antes → después) |
|---|---|---|---|---|
| Claude Code | 2.1.332 (Claude Code) | vivo, pid>0, 100x30, 1336 bytes | ok, vivo, 120x40 | 1336 → 4027 |
| Codex CLI | codex-cli 0.172.0 | vivo, pid>0, 100x30, 2397 bytes | ok, vivo, 120x40 | 2397 → 5394 |
| OpenCode | opencode v2.4.2 | vivo, pid>0, 100x30, 23350 bytes | ok, vivo, 120x40 | 23350 → 63481 |

Ejecutada el 2026-11-29 con `powershell -NoProfile -ExecutionPolicy Bypass
-File .\scripts\windows-agents-check.ps1`:

```
probando claude con C:\Users\mange\.local\bin\claude.exe
probando codex con C:\nvm4w\nodejs\codex.cmd
probando opencode con C:\nvm4w\nodejs\opencode.cmd
tabla escrita en D:\test\harpe\crates\harpe-server\fixtures\windows_agents.json
PRUEBA4 OK: tres agentes arrancan, responden al teclado y se redimensionan en Windows
```

`cargo test -p harpe-server --test windows_agents`: 5 tests en verde.

## Límites

- La Prueba 4 no cubre la calidad visual de la TUI ni 30 minutos de uso: eso
  sigue siendo la Prueba 1, que aún tiene pendiente la sesión larga de uso real.
- El teclado se mide como respuesta observable en el scrollback, no como una
  inspección del contenido del prompt. La prueba no afirma que el modelo haya
  respondido ni que las credenciales sean válidas.
- Codex necesita esperar el arranque de su TUI antes de medir el reposo; el
  guion usa 3 segundos y un máximo de 40 sondeos de 300 ms.
- Claude y Codex están verificados en este entorno con esas versiones; el
  documento base los seguirá tratando como agentes documentados fuera de él.
- No hay daemon nuevo, protocolo nuevo, hooks de producto, configuración
  global, push ni llamada a modelo propia; verificado y commiteado en `23a2cbc`.
