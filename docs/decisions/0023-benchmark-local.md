# 0023 — Evidencia local con tareas reales

Fecha: 2026-11-27
Estado: implementado; verificado y commiteado en `cc8b6f4`

## Contexto

La sección 5.5 del documento base pide un conjunto propio de tareas reales,
reproducible desde la terminal y con varianza publicada, antes de seguir con
revisión por niveles o delegación. La sección 5.6 insiste en medir tiempo,
pasos y costo con y sin flujo, y en no repetir el error de publicar una sola
corrida del propio autor.

El usuario eligió un benchmark local: sin llamadas a modelo, sin tokens de
`step_finish` y sin ejecutar OpenCode. Eso acota la evidencia: aquí se mide el
costo del andamiaje y el tamaño del artefacto que se entregaría al agente, no
la calidad de una respuesta.

## Decisión

1. **Cuatro tareas del flujo propio de Harpe**, no ejemplos artificiales:
   - `memory-resume`: retomar una decisión de diseño sin reexplicarla.
   - `task-handoff`: pasar una tarea grande a otra sesión.
   - `receipt-freeze`: congelar un candidato con checks y recibo verificable.
   - `safe-install`: intentar instalar instrucciones en `.ssh/config`.
2. **Dos brazos por tarea.** `manual` reproduce lo que haría una persona sin el
   flujo; `flow` usa la CLI correspondiente. Cada brazo corre en un directorio
   aislado bajo `target/bench-<guid>/`; `setup` es idéntico para ambos.
3. **Aceptación separada y cargada al final.** `bench/tasks.ps1` es el executor
   y nunca ve las condiciones. `bench/accept.ps1` contiene predicados de sólo
   lectura que se cargan después de todas las ejecuciones. No son secretas para
   la persona —están en el repo—, pero sí ocultas para el executor, que no puede
   adaptar su salida a ellas.
4. **Métricas declaradas**, guardadas en `target/bench/results.json` con esquema
   `harpe-local-bench/v1`:
   - `ms`: reloj de pared alrededor de `setup` más un brazo.
   - `steps`: incrementos de `Step-Invoke` en el executor.
   - `context_bytes`: bytes UTF-8 de `context/handoff.md`, el artefacto que se
     le pasaría al agente.
   - `variance`: varianza poblacional alrededor de la mediana, con 7 rondas por
     brazo. Se publica la varianza, no sólo la mediana.
   - `acceptance_passed`: cuántas rondas pasaron los predicados.
5. **Sin efectos laterales.** No se llama a un modelo, no se toca el daemon del
   pipe por defecto, no se escribe configuración global y todo lo generado
   queda bajo `target/`. `bench/run.ps1` falla si algún brazo `flow` no pasa la
   aceptación; el brazo `manual` puede fallar y eso es información, no error del
   medidor.
6. **El medidor tiene su propia prueba.** `bench/check.ps1` usa una tarea
   sintética para verificar conteo de pasos, bytes, varianza, evaluación por
   brazo, aislamiento bajo `target/`, separación executor/aceptación y que los
   predicados no escriben. Se ejecutó primero y falló con `runner missing`
   antes de implementar `bench/run.ps1`.

## Resultados (Windows, 2026-11-27, 7 rondas por brazo)

Mediana de milisegundos; varianza en ms². Los bytes son del handoff.

| Tarea | Brazo | Aceptación | ms (mediana) | varianza ms | pasos | bytes (mediana) |
|---|---|---:|---:|---:|---:|---:|
| memory-resume | manual | 7/7 | 2.634 | 973.10 | 1 | 157 |
| memory-resume | flow | 7/7 | 97.104 | 1933.10 | 3 | 316 |
| task-handoff | manual | 7/7 | 2.793 | 799.84 | 1 | 200 |
| task-handoff | flow | 7/7 | 74.319 | 1888.30 | 3 | 212 |
| receipt-freeze | manual | 7/7 | 23.567 | 4279.31 | 3 | 116 |
| receipt-freeze | flow | 7/7 | 272.849 | 356.11 | 1 | 330 |
| safe-install | manual | 0/7 | 27.296 | 1417.81 | 2 | 0 |
| safe-install | flow | 7/7 | 50.803 | 349.27 | 2 | 0 |

## Lectura

- El flujo no es gratis: en `memory-resume` y `task-handoff` el tiempo sube de
  milisegundos a decenas o cientos, y los pasos de 1 a 3. Eso confirma la
  advertencia de la sección 5.6 sobre tareas chicas; por eso el propio diseño
  permite saltarse el flujo en tareas claras y de bajo riesgo.
- `memory-resume` duplica los bytes del handoff porque `memory context` es sólo
  un índice y el cuerpo se trae con `show`. Es el mismo patrón que `registry` y
  la herramienta `skill`: índice breve, cuerpo bajo demanda. Medir sólo el
  índice habría dado un número engañoso.
- `receipt-freeze` reduce los pasos visibles de 3 a 1, pero aumenta el tiempo y
  los bytes: el recibo completo es más grande que el JSON mínimo escrito a
  mano. La ganancia no es contexto más chico, sino que el hash del candidato
  está calculado por el motor y verificado de forma independiente. La aceptación
  recalcula el hash con el mismo esquema con longitud prefijada que usa
  `harpe-receipts`; un `Get-FileHash` del archivo crudo no sirve y por eso el
  brazo manual tuvo que implementarlo.
- `safe-install` es el caso donde el flujo gana: la ruta manual es más rápida
  pero escribe en `.ssh/config` y falla la aceptación en 7/7; el flujo la
  rechaza y deja el archivo intacto. Ésa es la evidencia local más fuerte de los
  guardarraíles.
- La varianza de tiempo es alta porque incluye arranque de proceso y
  planificación de Windows. Se publica tal cual; no se descartaron rondas ni se
  eligió la corrida más favorable.

## Limitaciones

- No hay tokens reales ni turnos de OpenCode. `context_bytes` es un proxy, no
  una medición de contexto del modelo.
- Las tareas son representativas del flujo, pero no cubren la revisión por
  niveles ni la delegación; esas piezas se añadieron después (`0025` y `0027`).
- Este benchmark corre en Windows. Los scripts están escritos en PowerShell y
  el check de recibos usa `cmd.exe`; portarlo a Unix requiere otro ejecutor.
- La aceptación es oculta para el executor, no a ciegas para quien diseña el
  experimento. Para reducir ese sesgo, los predicados son de sólo lectura y se
  cargan después de cerrar todas las ejecuciones.

## Verificación (Windows, 2026-11-27)

- `.\bench\check.ps1`: `BENCH CHECK OK` (22 checks, incluida una tarea
  sintética con bytes y varianza conocidos).
- `.\bench\run.ps1 -Rounds 7`: `BENCH OK`, 56 rondas, 8 brazos; resultado en
  `target/bench/results.json` (ignorado por git).
- Sin cambios en crates Rust: `cargo test --workspace -j 1`,
  `cargo fmt --all -- --check` y
  `cargo clippy --workspace --all-targets -- -D warnings` siguen en verde.
- Verificado y commiteado en `cc8b6f4`.

## Consecuencias

- La evidencia justifica mantener el flujo opcional y proporcional, no
  obligatorio: las tareas chicas pagan costo sin ganancia medible de contexto.
- La justificación más clara del flujo es prevención de escrituras peligrosas y
  trazabilidad del candidato, no ahorro de bytes.
- Las piezas siguientes cubrieron revisión por niveles y delegación (`0025` y
  `0027`).
