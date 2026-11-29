# 0015 — Flujo propio, slice 1: memoria de proyecto en archivos

Fecha: 2026-11-26
Estado: implementado; verificado y commiteado en `7f290f3`

## Contexto

Con el MVP fase 1 cerrado (`docs/decisions/0014`) corresponde empezar el flujo
propio de la sección 5 del documento base (`D:\test\spike1-v2\Agents.md`). La
sección 5.5 advierte explícitamente contra la sobreingeniería y recomienda
empezar por «memoria en archivos, estados y recibos de checks automáticos»,
dejando la revisión por niveles y la delegación para después. El usuario eligió
empezar por memoria en archivos, sin worktrees, revisión ni delegación.

La sección 5.3 pide archivos planos en el repo, editables a mano y versionables,
con motivo y fecha por entrada, manejo desde CLI y un resumen corto inyectable
al abrir un agente. El riesgo a evitar es convertir esto en una base de datos,
un servicio o una capa de configuración externa.

## Decisión

1. **Crate nueva `harpe-memory`.** Es una biblioteca chata, sin tokio, sin pipe
   y sin dependencias del daemon; el único binario del workspace (`harpe`) la
   usa para exponer `harpe memory`. El workspace pasa a tener siete crates.
2. **Un directorio, un archivo por entrada.** El directorio por defecto es
   `.harpe/memory` relativo al directorio de trabajo, configurable con
   `--dir`; no se escribe configuración global. `init` crea el directorio y un
   `.gitkeep` para que pueda versionarse vacío. Cada entrada es `id.md`:
   un encabezado `# título`, cuatro líneas `- fecha:`, `- tipo:`, `- motivo:`,
   `- etiquetas:`, y el cuerpo Markdown. No hay índice: editar un archivo a
   mano se refleja en la siguiente lectura. El parser tolera un BOM UTF-8 al
    inicio, porque `Set-Content -Encoding UTF8` de Windows PowerShell 5.1 lo
    escribe y editar a mano desde Windows es un caso de uso normal.
3. **Identidades estables.** El id es `AAAAMMDD-slug-uuid8`, se usa también como
   nombre de archivo y nunca cambia aunque se edite el título. La escritura es
   atómica (archivo temporal y `rename`). `get` sólo acepta caracteres alfanuméricos,
   `-` y `_`, así que un id no puede escapar del directorio.
4. **Operaciones mínimas.** `init`, `add`, `search`, `show` y `context`. `add`
   exige título y motivo; `search` es substring insensible a mayúsculas con
   puntaje (título > motivo/etiquetas > cuerpo), filtro por etiqueta y límite;
   `show` imprime el Markdown exacto; `context` imprime un resumen acotado de
   títulos, fechas y motivos, sin cuerpos. `add` y `search` devuelven JSON para
   que un agente pueda usarlos sin TUI.
5. **Topes duros.** Título 120 caracteres, motivo 400, cuerpo 8000 bytes,
   hasta 8 etiquetas de 32 caracteres y tipos `decision`, `convention`,
   `learning` o `note`. `context` respeta un máximo de caracteres y truncatea
   en límites de carácter, sin romper UTF-8.
6. **Sin secretos por diseño… con heurística.** Antes de escribir se rechazan
   asignaciones típicas (`API_KEY=`, `token:`, `password`, etc.), bloques de
   clave privada y prefijos conocidos (`sk-`, `ghp_`, `github_pat_`, `xoxb-`,
   `AKIA`). Es una red conservadora: prefiere falsos positivos antes que
   guardar una credencial. No es una garantía; los archivos quedan versionables
   y auditables a mano.
7. **Fechas sin dependencia nueva.** `date_utc` convierte `SystemTime` con el
   algoritmo civil-from-days. `anyhow`, `serde` y `uuid` ya estaban en el
   workspace y en `Cargo.lock`; no se agregó ninguna crate nueva ni ninguna
   licencia nueva. El reloj se inyecta en `AddRequest` para poder testearlo.
8. **Sin inyección automática todavía.** `harpe memory context` es el punto de
   costura: produce el resumen, pero esta versión no lo inyecta en el PTY, no
   escribe `AGENTS.md`, no instala hooks y no cambia el protocolo JSON-RPC ni
   `session.list`. La inyección se decide en un slice posterior, con
   confirmación explícita antes de tocar archivos de instrucciones del agente.

## Alcance explícito

- No hay tareas proporcionales, máquina de estados del flujo, recibos, revisión
  por riesgo ni delegación en este slice.
- No hay búsqueda semántica ni embeddings: sólo substring literal determinista y barata.
- No hay cifrado, sincronización, servidor ni acceso remoto: son archivos locales.
- `harpe memory` no necesita daemon; funciona con el pipe por defecto caído.

## Tests

- `crates/harpe-memory/src/lib.rs`: roundtrip del formato Markdown, tolerancia
  a BOM UTF-8 y heurística de secretos (3 tests unitarios).
- `crates/harpe-memory/tests/store.rs`: formato con fecha/motivo/etiquetas,
  edición manual sin índice, edición con BOM de PowerShell 5.1, ranking y
  límites de búsqueda, resumen acotado y determinista, topes y secretos
  rechazados, ids que no salen del directorio, fechas UTC conocidas (8 tests).
- `scripts/memory-check.ps1`: verificación no interactiva de `init`, `add`,
  lectura del archivo, edición a mano con y sin BOM, `search`, `show`,
  `context`, rechazo de secretos y rechazo de path traversal, todo en un
  directorio temporal bajo `target/`.
- `cargo test --workspace -j 1`: 138 passed, 0 failed (127 del MVP más 11 nuevos).
- `cargo fmt --all -- --check`: limpio.
- `cargo clippy --workspace --all-targets -- -D warnings`: exit 0 (sólo los dos
  warnings preexistentes del manifest).
- `cargo build --release -j 1`: exit 0.
- `scripts\memory-check.ps1`: `MEMORY CHECK OK`.
- `scripts\smoke.ps1`: `SMOKE OK`.

## Verificación (Windows, 2026-11-26)

- `CARGO_TARGET_DIR` aislado en
  `C:\Users\mange\AppData\Local\Temp\opencode\harpe-verify-target-17`. No se
  tocó `target/release`, no se cerraron ventanas ni se reinició el daemon del
  pipe por defecto.
- No hay verificación interactiva nueva: este slice no cambia TUI, PTY ni
  protocolo. Verificado y commiteado en `7f290f3`.

## Consecuencias

- La memoria puede empezar a usarse hoy en cualquier repo ejecutando
  `harpe memory --dir .harpe/memory ...`; los archivos se pueden commitear como
  parte del proyecto.
- Un daemon o cliente antiguo no nota ningún cambio: no hay nuevos campos en
  el protocolo ni nuevos métodos JSON-RPC.
- El siguiente slice puede construir sobre `context`: decidir cómo inyectarlo
  sin pisar `AGENTS.md` ni la configuración global, y recién después pasar a
  tareas proporcionales y estados derivados de archivos.
