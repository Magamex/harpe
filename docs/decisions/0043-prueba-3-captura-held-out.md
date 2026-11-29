# 0043 — Prueba 3 cerrada: captura held-out con PTY y eventos alineados

Fecha: 2026-11-28
Estado: implementado; verificado y commiteado en `a9780a6`

## Contexto

`0004` dejó declarada la limitación de la prueba 3: la precisión del detector
era in-sample, las reglas se derivaron de los mismos frames usados para
validarlas, y faltaban permiso denegado, error, retry y cierre forzado. El
intento del spike no pudo alinear eventos porque importaba `@opencode/plugin`,
que ya no resuelve; el nombre correcto es `@opencode-ai/plugin`. Instalarlo
estaba fuera de las restricciones de aquella prueba.

En esta corrida se comprobó que OpenCode V2.4.2 descubre un plugin `.js` local
en `.opencode/plugins/` sin instalar paquetes ni tocar configuración global.
Eso permite capturar observaciones reales del agente con timestamps y alinearlas
con los bytes del PTY, que era el bloqueo original.

## Decisión

1. **Plugin de captura local.** `scripts/detector-held-out/capture.js` se copia
   al directorio aislado de cada sesión. Sólo lee
   `capture/config.json`, suscribe a `ctx.event.subscribe()`, registra hooks de
   permiso, herramienta y retry, y appending eventos con
   `timestamp`, `kind` y `payload` en `capture/events.jsonl`. No instala nada,
   no escribe configuración global, no crea paneles ni llama a un modelo por su
   cuenta.
2. **Captura por el pipe privado.** `scripts/detector-held-out-check.ps1` abre
   un daemon Harpe en un nombre de pipe propio, lanza sesiones OpenCode reales
   en directorios aislados y lee `session.attach` con `ReadLineAsync` para no
   perder bytes por timeout. Cada chunk lleva el instante de recepción; los
   eventos del plugin llevan su `timestamp` ISO. Ambos se convierten al mismo
   `t0` (justo antes de `server new`) y se escriben como `start`, `output`,
   `end`, `plugin_event` y `ground_truth` en el formato que ya lee `runner.rs`.
3. **Etiquetas declaradas, no ajustadas.** El script deriva cada etiqueta de un
   evento observado con una tabla declarada (por ejemplo `permission.evaluate`
   con `effect != allow` → `WaitingPermission`, `tool.execute.after` con
   `exit != 0` → `Error`, `session.retry` con `decision.retry` → `Retrying`).
   Las etiquetas se ordenan por `(t_ms, orden de log)` y se deduplican entre
   escenarios, porque el detector es un único flujo continuo. Las reglas de
   pantalla no intervienen en las etiquetas.
4. **Cinco escenarios.** `happy` (Working/Done), `permission` (denegación real:
   el hook muta `event.effect` a `deny`, el archivo no se crea y aparece
   `session.tool.failed`), `error` (`exit 7` real con `metadata.exit=7`),
   `retry` y `forced` (muerte del proceso con `Stop-Process` y `mark_closed`).
   El escenario de retry usa una decisión **declarada por el plugin**: no hay
   fallo de proveedor determinista en el arnés offline. Se registra con
   `declared: true` y se documenta como tal; no se finge un evento del agente.
5. **Mapa ampliado.** `plugin_events.rs` añade el hook `session.retry` con
   `decision.retry == true` → `Retrying` y `false` → sin cambio, con tests.
   Es la única extensión al mapa; el daemon, el protocolo y los hooks del
   producto no cambian.
6. **Fixtures versionadas.** `crates/harpe-detector/fixtures/held_out_v2.jsonl`
   y `held_out_v2_heuristics.jsonl` se guardan con el código, sin secretos. El
   segundo contiene sólo bytes de PTY del escenario `happy` y sirve para
   comprobar que las heurísticas siguen reconociendo `Working` y `Done` sin
   eventos; no lleva etiquetas y no se usa para afirmar precisión.
7. **El script verifica.** Además de grabar, ejecuta `harpe-detector run` sobre
   el fixture, exige `accuracy >= 95%` y presencia de `WaitingPermission`,
   `Error`, `Retrying` y `Closed`, y termina con `HELD-OUT OK`.

## Resultado medido (Windows, 2026-11-28, OpenCode 2.4.2)

- 19 etiquetas, **100 % (19/19)**, 0 falsos positivos, 0 falsos negativos,
  desplazamiento medio de 27,5 ms.
- Por estado: `Done 7/7`, `Working 8/8`, `WaitingPermission 1/1`, `Error 1/1`,
  `Retrying 1/1`, `Closed 1/1`.
- El replay sin eventos del escenario `happy` produce `Unknown→Done`,
  `Done→Working`, `Working→Done` y `Working→Closed` por heurística/proceso.

## Alcance explícito

- No cambia el daemon, el protocolo JSON-RPC, los hooks del producto ni la
  configuración global. El plugin vive bajo `target/` y el script no lo
  instala en el sistema.
- No se afirma precisión general: el conjunto es una captura nueva con un
  modelo distinto, pero las reglas de pantalla siguen siendo las de `0004` y
  el escenario de retry es declarado. La limitación in-sample de esas reglas
  no desaparece por completo; lo que se cierra es la captura alineada y la
  cobertura de estados.
- La precisión se mide con el detector completo (bytes + eventos + muerte de
  proceso) contra etiquetas derivadas del log del plugin. No se mide una
  precisión independiente de las heurísticas sobre los cuatro estados nuevos.
- No se lanza un modelo desde Harpe; el único agente invocado es OpenCode. No
  se commitea, pushea ni aprueba nada automáticamente.

## Tests

- `crates/harpe-detector/tests/held_out_capture.rs`: 6 contratos (fixture
  bien formado y monótono, cobertura de estados, alineación evento/etiqueta,
  precisión ≥ 95 % sin falsos negativos, heurísticas sin eventos y mapeo del
  hook de retry).
- `crates/harpe-detector/src/plugin_events.rs`:
  `retry_hook_maps_only_when_retrying` añadido a los 21 tests de biblioteca.
- Regresión: toda la suite del workspace y el script
  `scripts/detector-held-out-check.ps1` de extremo a extremo.

## Verificación (Windows, 2026-11-28)

- `cargo fmt --all -- --check` y `cargo test --workspace -j 1`: en verde.
- `cargo clippy --workspace --all-targets -- -D warnings` y
  `cargo build --release`: en verde.
- `cargo test -p harpe-detector`: 22 tests de biblioteca y 6 de integración,
  todos correctos.
- `scripts/detector-held-out-check.ps1`: cinco escenarios reales y
  `HELD-OUT OK: 100%`.
- `git diff --check`: sin errores. Sin push.
