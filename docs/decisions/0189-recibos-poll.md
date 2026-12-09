# 0189 — El poll deja de leer todos los recibos

Fecha: 2026-12-09
Estado: propuesta (diseño; sin implementar)

Base: `0bb7ab8` (master, después del fix 0.24 `90f1147`). En esa base **0188 ya está decidida y commiteada** (`docs/decisions/0188-recibos-home.md`); su implementación está en curso, sin commitear. Esta pieza es la **0189**, la siguiente a los recibos visibles: lleva al poll la misma idea de lectura acotada que 0188 usa en el visor.

## Contexto

0188 propone (y está en implementación) el visor del recibo en la home con un escaneo acotado: agrupa por la fecha del id y no `stat`ea todo. Pero **el poll no cambia con eso**: `workflow::observe_with_status` (llamado en cada `/api/state` y en cada tick de la TUI) sigue haciendo `ReceiptStore::list()`, que lee y parsea **todos** los recibos; y `bind_receipt` lo repite por cada sesión con candidato. El escaneo acotado queda del lado de la web; el flujo no lo usa.

Medido en esta máquina (Windows, release, banco sintético fuera del repo, recibos de 22 KB con 5 checks de 4.000 caracteres):

| Recibos | `ReceiptStore::list()` | `newest()` propuesto | `for_candidate()` propuesto |
|---|---|---|---|
| 200 | **109 ms** | — | — |
| 1.000 (22 MB) | **682–794 ms** (tres corridas finales; 143–261 en dos corridas con caché más tibia) | **2–6 ms** | **0–1 ms** |

El costo no es el parseo: es el `read_dir` + `metadata` de cada archivo. A 1.000 recibos, un solo `observe_with_status` se come el presupuesto entero de `/api/state` (700/900 ms) y con tres sesiones con candidato `bind_receipt` lo multiplica; la respuesta sale `partial` y la TUI también paga el tick. Un proyecto que corre checks unas pocas veces al día llega a 1.000 recibos en menos de un año.

La medición manda la forma: **no se toca el formato ni la UI**; se cambia cómo se busca (por la fecha del id y por el prefijo del candidato que el id ya contiene) y se conserva el resultado.

## Decisión

### 1. Dos lecturas nuevas en el store (aditivas)

En `harpe-receipts`, junto a `list()` (que queda igual para `harpe receipts list`):

- `pub fn newest(&self) -> Result<Option<Receipt>>`: agrupa los nombres por la fecha del id (`YYYY-MM-DD-`), recorre los días de más nuevo a más viejo, y dentro del día ordena por **mtime**. Lee el primero que parsea y devuelve `None` si no hay o si el directorio no existe. Un archivo roto se **omite** y se prueba el siguiente; hoy un solo roto hace fallar `list()` y el flujo pierde el veredicto.
- `pub fn for_candidate(&self, candidate: &str) -> Result<Option<Receipt>>`: el id ya incluye los **primeros 12 hex** del candidato (`<fecha>-<candidate12>-<uuid>`); filtra los nombres que contienen `-<candidate12>-`, los ordena por mtime y parsea hasta encontrar uno cuyo `candidate` completo coincida. Tope `MAX_CANDIDATE_FILES = 20` para una colisión patológica de prefijo; sin coincidencia, `None`. Un candidato que no sea 64 hex (o vacío) devuelve `None` sin tocar el disco.
- Las dos son de sólo lectura y no agregan dependencias. La regla de orden es la misma que ya usa el visor de 0188 (día del id, después mtime), así el flujo y la home no pueden discrepar sobre cuál es el recibo más nuevo.

### 2. El flujo usa las lecturas nuevas

- `workflow::observe_with_status`: `receipts.newest()` en vez de `list()`; `latest_receipt_verdict` y `receipt_candidate` salen del mismo recibo.
- `workflow::bind_receipt`: `receipts.for_candidate(candidate)` en vez de `list()` + `find`; si no hay recibo para ese candidato, no cambia nada (el más nuevo queda y las reglas `stale`/`missing` deciden como hoy).
- `ReceiptStore::list()` no cambia y sigue siendo el de la CLI; ningún llamador necesita leer todo en el poll.

### 3. Lo que cambia de semántica, dicho

- El "más nuevo" se decide por la **fecha del id** y después por mtime (antes: mtime global). Un recibo de un día anterior con mtime tocado a mano ya no gana; es la misma regla que el visor.
- Un archivo roto ya no oculta el veredicto: se saltea.
- Un recibo cuyo nombre no contiene el prefijo del candidato (renombrado a mano, fuera del contrato del store) no se ata; el flujo cae a `verificar`/`missing` como si no existiera. No se inventa una búsqueda total.

## Tests

Unitarios (`crates/harpe-receipts/src/lib.rs`, +5):
1. `newest`: con recibos de tres días y mtimes cruzados, gana el del día más nuevo; dentro del día, el mtime más alto; directorio ausente o vacío → `None`.
2. `newest`: el archivo más nuevo está roto → se saltea y devuelve el anterior válido; si todos están rotos → `None`, sin error.
3. `for_candidate`: entre 100 recibos encuentra el del candidato exacto; dos candidatos con los mismos 12 hex → el `candidate` completo decide; sin coincidencia → `None`.
4. `for_candidate`: el recibo del candidato es el más viejo de 100 → igual se encuentra (el filtro es por nombre, no por ventana de días).
5. `for_candidate`: candidato vacío, corto o no hex → `None` sin pánico; un archivo con prefijo pero JSON roto se saltea y sigue con el siguiente.

Unitarios (`crates/harpe-tui/src/workflow.rs`, +2):
6. `observe_with_status`: un recibo nuevo roto + uno viejo válido → `latest_receipt_verdict` es el válido (hoy sería `None` y `problemas`).
7. `bind_receipt`: el recibo del candidato está enterrado bajo 30 recibos de otros candidatos → se ata; sin coincidencia, `receipt_candidate` queda como estaba.

Regresiones (sin tests nuevos de HTTP/UI): `serve/receipts.rs` (visor de 0188) no cambia; `tests/serve.rs` y `tests/home_ui.rs` siguen verdes con 0, 1 y varios recibos; `/api/state` y la home no cambian de forma.

Targets: **159 hoy → 159**. Tests en la lib de `harpe-receipts` y de `harpe-tui`; no hay archivo de test nuevo.

## Verificación manual (Windows, PTY real)

1. `cargo test -p harpe-receipts --lib` + `cargo test -p harpe-tui --lib` y `target/verify-all.ps1` en 159.
2. Banco de 1.000 recibos en un `.harpe/receipts` temporal: `harpe workflow state` y `/api/state` con `harpe serve`; medir antes/después (el antes con `list()` ronda 0,7 s por llamada; el después, pocos ms). La TUI (`e`) y la home muestran el mismo veredicto que antes.
3. Un recibo nuevo con JSON roto y uno viejo válido: el flujo conserva el veredicto del válido (no `sin recibo`).
4. Un candidato cuyo recibo quedó debajo de 100 recibos de otros: `harpe workflow state --panel` y la home lo atan al candidato actual; sin recibo, sigue `verificar`.
5. El visor de 0188 sigue mostrando el más nuevo y el detalle; el CLI `harpe receipts list` sigue devolviendo todo.

## Alcance explícito

- Sin endpoints, UI, formato de recibo, `/api/state`, `Flow` ni esquemas nuevos.
- Sin correr checks, sin borrar ni escribir recibos.
- Sin cambiar `ReceiptStore::list()` ni el CLI `harpe receipts list`.
- Sin tocar la lectura de tareas del poll (son menos y tienen su propia caché; si crecen, es otra pieza).
- Sin daemon, protocolo ni flags; sin dependencias nuevas.

## Compatibilidad

- Métodos **aditivos** en `harpe-receipts`; el formato del recibo y los archivos existentes se leen igual.
- El único cambio observable es el orden del "más nuevo" (día del id, después mtime), ya usado por el visor de 0188, y que un recibo roto ya no oculta el veredicto.
- `harpe workflow state`, `harpe agents`, el mux y la web usan el mismo `observe`/`bind_receipt`: todos se benefician sin cambiar su contrato.
- Un recibo renombrado a mano (id sin el prefijo del candidato) deja de atarse; está fuera del contrato del store y el flujo lo trata como ausente.

## Consecuencias

- El costo del poll deja de crecer con los recibos: `newest()` 2–6 ms y `for_candidate()` 0–1 ms frente a 109 ms (200) y ~0,7 s (1.000). El presupuesto de `/api/state` y el tick de la TUI quedan protegidos.
- El flujo y el visor usan la misma regla de "más nuevo", así que no pueden mostrar recibos distintos.
- Un recibo roto ya no borra el veredicto; se saltea.
- Queda anotado, fuera: indexar recibos, acotar la lectura de tareas y cualquier cambio de formato.
