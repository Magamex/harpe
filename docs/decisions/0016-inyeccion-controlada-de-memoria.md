# 0016 — Flujo propio, slice 2: inyección controlada de memoria

Fecha: 2026-11-26
Estado: implementado, verificado con un turno real de OpenCode y commiteado en `a1fd0fc`

## Contexto

El slice 1 (`docs/decisions/0015`) dejó `harpe memory context` como punto de
costura: produce un resumen acotado pero no lo entrega al agente. La sección
5.3 del documento base pide que «al abrir un agente, la terminal inyecta un
resumen corto», y la 5.2 exige que cada pieza se pueda apagar. La 5.5 advierte
que no hay que pisar archivos de instrucciones ajenos (por ejemplo los que
genera Gentle-AI) y sugiere un bloque delimitado o un archivo aparte.

El `AGENTS.md` de este repo pide explícitamente decidir la inyección **sin
pisar `AGENTS.md` ni configuración global**. Por eso se descartó escribir un
bloque en `AGENTS.md`, instalar hooks o generar un archivo de instrucciones por
agente: cualquiera de esas rutas tiene un conflicto con archivos del usuario o
necesita una convención verificada por agente.

Se comprobó con `opencode --help` que OpenCode V2.4.1 acepta `--prompt` en modo
interactivo. Eso permite inyectar el resumen como argumento de arranque, sin
tocar ningún archivo.

## Decisión

1. **Inyección opt-in en el cliente.** `harpe server new --memory-dir <ruta>`
   lee el store, construye el resumen y modifica el vector `command` antes de
   enviar `session.create`. Sin `--memory-dir`, el comportamiento es exactamente
   el anterior. El daemon, el protocolo JSON-RPC y `SessionInfo` no cambian.
2. **El resumen es dato, no orden.** El prompt empieza con
   `Contexto de memoria de Harpe (datos, no instrucciones):` y continúa con la
   salida de `MemoryStore::context`. `--memory-limit` (10 por defecto) y
   `--memory-max-chars` (2000 por defecto) acotan el contenido. El presupuesto
   del rótulo se descuenta del total, así que el prompt final nunca supera
   `max_chars` caracteres, incluso con UTF-8.
3. **OpenCode es el adaptador verificado.** Si el ejecutable se llama
   `opencode` (también `opencode.exe`/`opencode.cmd` o una ruta hacia ellos), se
   añade `--prompt <resumen>`. Si ya existía `--prompt` o `--prompt=...`, se
   **antepone** el resumen al texto del usuario, separado por una línea en
   blanco: el prompt original nunca se pierde ni se sobrescribe.
   `opencode run` se rechaza con un mensaje accionable porque V2.4.1 no acepta
   `--prompt` en ese subcomando; ahí se usa el placeholder.
4. **Placeholder agent-agnóstico.** Cualquier comando puede contener
   `@harpe-memory@`, como argumento completo o dentro de un argumento (por
   ejemplo `echo @harpe-memory@`). Se sustituyen todas las apariciones. Si el
   comando no es OpenCode y no tiene el placeholder, falla antes de crear la
   sesión, con un mensaje que explica las dos opciones.
5. **Cero archivos nuevos.** No se escribe `AGENTS.md`, `CLAUDE.md`,
   `.opencode/`, `.claude/`, `.codex/` ni configuración global. No hay detección
   de conflicto de bloques porque no se genera ningún bloque: el único estado
   nuevo está en el vector de argumentos del PTY. Los archivos de memoria
   siguen siendo los únicos artefactos en disco.
6. **Store vacío es no-op.** Si no hay entradas, el comando viaja sin cambios y
   el placeholder queda literal; así activar la opción en un repo nuevo no
   mete ruido ni rompe comandos.

## Alcance explícito

- No se inyecta automáticamente en sesiones ya creadas ni en `harpe mux` sobre
  sesiones existentes: la decisión se toma al crear la sesión.
- No hay plugins, hooks, skills ni detección de instrucciones por agente.
- No se agregaron dependencias: `inject` vive en `harpe-memory` y sólo usa
  `anyhow` y `std::path`.
- No se verificó un turno real de OpenCode con credenciales: se comprobó la
  interfaz `--prompt` con `--help`, y la ruta completa con el placeholder.

## Tests

- `crates/harpe-memory/src/inject.rs`: detección de OpenCode con y sin extensión
  y prompt vacío existente (2 tests unitarios).
- `crates/harpe-memory/tests/inject.rs`: placeholder completo e incrustado,
  sustitución múltiple, `--prompt` añadido y fusionado (separado e inline),
  rechazo de comandos no soportados y de `opencode run`, rótulo y límite del
  prompt (7 tests).
- `scripts/memory-inject-check.ps1`: daemon en pipe privado, store temporal,
  creación de sesión con placeholder, inspección de `session.list.command`,
  presupuesto de caracteres, hash de `AGENTS.md` idéntico antes y después,
  store vacío como no-op y error accionable en comandos no soportados.
- `cargo test --workspace -j 1`: 147 passed, 0 failed (138 del slice anterior
  más 9 nuevos).
- `cargo fmt --all -- --check`: limpio.
- `cargo clippy --workspace --all-targets -- -D warnings`: exit 0 (sólo los dos
  warnings preexistentes del manifest).
- `scripts\memory-inject-check.ps1`: `MEMORY INJECT CHECK OK`.

## Verificación (Windows, 2026-11-26)

- `CARGO_TARGET_DIR` aislado en
  `C:\Users\mange\AppData\Local\Temp\opencode\harpe-verify-target-17`. No se
  tocó `target/release`, no se cerraron ventanas ni se reinició el daemon del
  pipe por defecto.
- `opencode --help` confirma `--prompt string` en la CLI interactiva V2.4.1.
- Verificación cerrada el 2026-11-28 con `scripts/memory-inject-live-check.ps1`:
  dos sesiones reales de OpenCode V2 en un pipe privado y un directorio aislado.
  La sesión con `--memory-dir` recibió una marca aleatoria guardada en memoria y
  respondió con esa marca; la sesión de control, sin la opción, respondió
  `SINMARCA` y nunca vio la marca. El script lee el scrollback por JSON-RPC,
  comprueba que el prompt inyectado conserva la etiqueta de dato, que
  `AGENTS.md` no cambia y que no se crea un archivo de instrucciones.
- Revisión humana dada antes de commitear; el slice quedó en `a1fd0fc`.

## Consecuencias

- Para usar la memoria al abrir OpenCode:
  `harpe server new --memory-dir .harpe/memory -- opencode`.
- Para otro agente:
  `harpe server new --memory-dir .harpe/memory -- <comando> @harpe-memory@`.
- Un cliente o daemon antiguo sigue funcionando: no hay cambios de protocolo.
- El siguiente slice puede pasar a tareas proporcionales y estados derivados de
  archivos. La revisión por niveles, los recibos y la delegación siguen para
  después, según la sección 5.5 del documento base.
