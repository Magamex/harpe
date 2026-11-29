# 0017 — Flujo propio, slice 3: tareas proporcionales

Fecha: 2026-11-26
Estado: implementado; verificado y commiteado en `b49cf87`

## Contexto

La sección 5.3 del documento base pide que una tarea se clasifique por cuánto
se entiende, el riesgo y si se puede retomar desde el diff —nunca por cantidad
de archivos—; que lo chico corra directo sin documento; y que lo grande deje
**un único documento** con especificación, avance y pendiente. Los traspasos
apuntan a ese archivo porque las paráfrasis sucesivas pierden requisitos.

Los slices anteriores cerraron memoria (`0015`) e inyección controlada (`0016`).
Este slice toma la pieza siguiente de la 5.5 sin adelantar la revisión por
niveles, los recibos ni la delegación.

## Decisión

1. **Clasificación determinista y explicable.** `TaskRequest` tiene tres
   entradas explícitas: `understanding` (`clear`/`unclear`), `risk`
   (`low`/`medium`/`high`) y `resumable_from_diff` (bool). Es grande si la
   comprensión es difusa, si el riesgo es medio o alto, o si no se puede retomar
   desde el diff. El motivo se devuelve con la decisión y se muestra al usuario.
   El tamaño del texto **no** influye: `classify` no mira longitudes.
2. **Lo chico no toca disco.** `TaskStore::create` devuelve un `TaskPlan` con
   `size: small`, `id: null`, `path: null` y un `prompt` que contiene título y
   especificación tal cual. No se crea directorio, archivo ni índice.
3. **Lo grande crea un solo archivo Markdown.** `.harpe/tasks/<fecha>-<slug>-<uuid8>.md`
   con fecha, tamaño, riesgo, comprensión, retomabilidad, `## Especificación`,
   `## Avance` y `## Pendiente`. Las últimas dos secciones son editables a mano;
   el placeholder `- (sin avance)` se ignora al releer. No hay índice: `list`
   escanea los `.md` del directorio y los ordena por fecha e id.
4. **El handoff apunta al archivo.** El `prompt` de una tarea grande es
   `Lee <ruta> y sigue la especificación; es el documento de la tarea, no un
   resumen.` No incluye la especificación para que no haya dos copias que
   divergir. `harpe tasks prompt <id>` regenera ese texto desde el archivo.
5. **Mismo cuidado que la memoria.** Ids validados como nombre de archivo
   (`[A-Za-z0-9_-]`, tope 128) para que `../` no escape del directorio. Topes de
   120 caracteres en el título y 8000 bytes en la especificación, validados
   **antes** de escribir. Se reutiliza `harpe_memory::contains_secret`, así que
   una especificación con `API_KEY=...` se rechaza. Escritura atómica con
   `.tmp` + `rename`. El parser tolera el BOM que escribe PowerShell 5.1.
6. **Apagable por pieza y agnóstico de agente.** No hay daemon, protocolo,
   hooks, worktrees ni archivos de instrucciones: `harpe tasks` es un CLI que
   sólo lee y escribe su directorio. `--dir` permite desactivarlo o moverlo sin
   tocar configuración global. No se inyecta en ningún agente automáticamente:
   el usuario decide si pasa el prompt devuelto.

## Interfaz

```powershell
harpe tasks init
harpe tasks plan --title 'Corregir un typo' --spec 'Cambiar Colour por Color.'
harpe tasks plan --title 'Migrar el esquema' --understanding unclear `
    --risk high --resumable false --spec-file spec.md
harpe tasks list
harpe tasks show <id>
harpe tasks update <id> --advance 'probé la migración' --pending 'falta el rollback'
harpe tasks prompt <id>
```

`plan`, `list` devuelven JSON; `show` y `update` imprimen el Markdown guardado.
`--resumable` acepta `true`/`false` explícitos (`ArgAction::Set`).

## Alcance explícito

- No hay estados derivados, recibos, delegación ni revisión por niveles: siguen
  para después, según la sección 5.5.
- No se agregaron dependencias externas: `harpe-tasks` usa `anyhow`, `serde`,
  `uuid` y `harpe-memory` (todos ya en el workspace).
- La fecha se calcula en UTC con aritmética civil propia, inyectando el reloj en
  `TaskRequest::now` para poder testearla sin dependencias de calendario.
- No se verificó un traspaso real entre agentes: se comprobó que el prompt
  generado apunta al archivo y que una edición manual se ve sin índice.

## Tests

- `crates/harpe-tasks/src/lib.rs` y `src/store.rs`: 4 tests unitarios
  (clasificación, fechas, parseo de enums, placeholders).
- `crates/harpe-tasks/tests/tasks.rs`: 7 tests de contrato (tarea chica sin
  documento, grande con documento, clasificación independiente del tamaño,
  formato del archivo, edición manual + BOM + `update`, ids seguros y
  limitaciones antes de escribir).
- `scripts/tasks-check.ps1`: 23 checks de extremo a extremo con el binario
  release, Directorio temporal bajo `target/`, sin daemon ni pipe.
- `cargo test --workspace -j 1`: 158 passed, 0 failed (147 del slice anterior
  más 11 nuevos).
- `cargo fmt --all -- --check`: limpio.
- `cargo clippy --workspace --all-targets -- -D warnings`: exit 0 (sólo los dos
  warnings preexistentes del manifest).
- `tasks-check.ps1`: `TASKS CHECK OK`; `memory-check.ps1`: `MEMORY CHECK OK`;
  `memory-inject-check.ps1`: `MEMORY INJECT CHECK OK`; `smoke.ps1`: `SMOKE OK`.

## Verificación (Windows, 2026-11-26)

- `CARGO_TARGET_DIR` aislado en
  `C:\Users\mange\AppData\Local\Temp\opencode\harpe-verify-target-17`. No se
  tocó `target/release`, no se cerraron ventanas ni se reinició el daemon del
  pipe por defecto.
- Verificado y commiteado en `b49cf87`.

## Consecuencias

- La pieza se puede ignorar por completo: si no se crea `.harpe/tasks`, el
  comportamiento de `harpe` es el de antes.
- El siguiente slice puede pasar a estados derivados de archivos (la barra
  lateral ya tiene notificación sobre `needs_decision`), o a los recibos de
  checks automáticos. La revisión por niveles y la delegación se cubrieron
  después en `0025` y `0027`.
