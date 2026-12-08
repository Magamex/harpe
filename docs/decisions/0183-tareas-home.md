# 0183 — Tareas y workflow en la home

Fecha: 2026-12-08
Estado: propuesta (diseño; sin implementar)

## Contexto

La home muestra sesiones, bandeja y RDD, pero no el trabajo en curso: las tareas de `.harpe/tasks` sólo se ven con `harpe tasks list` o abriendo los Markdown.

Investigación previa, con el código:

- `TaskStore::list(dir/tasks)` lee los `*.md`, ordenados por nombre, y parsea `TaskDoc { id, title, date, size, risk, understanding, resumable_from_diff, spec, advance, pending }`. **No hay RPC en el daemon**: es archivo + CLI (`plan`, `list`, `show`, `update`, `prompt`).
- No hay estado `review` ni `blocked` en una tarea: el único dato es `pending` (vacío = cerrada, con el placeholder `(sin pendiente)` ya filtrado por `clean`). Los estados del workflow son **por sesión**, no por tarea.
- `/api/state` ya lee las tareas en cada build (`observe_with_status` cuenta `open_tasks`), así que listarlas no agrega git ni un RPC: es una lectura de archivos chicos.
- El vínculo tarea↔sesión existe a medias: `routing::Size::Known { size, task, source }` lo calcula (audit del delegado o única tarea abierta), pero la vista JSON `routing::View` **descarta `task`**. Exponerlo es un campo aditivo.

## Decisión

### 1. Lista de tareas en `/api/state`, sin endpoint nuevo

`State` suma `tasks: Vec<TaskRow>` (aditivo, `harpe-web/v1`):

```json
{ "id": "t1", "title": "Corregir el parser", "size": "grande", "risk": "alto",
  "open": true, "date": "2026-12-06", "age_days": 2,
  "pending": 3, "advance": "probé el caso vacío", "sessions": ["opencode 3f9a1c02"] }
```

- `open` = `pending` no vacío; `age_days` desde `date` (fecha UTC, sin dependencias); `advance` es la última línea, acotada a 120; `pending` el conteo; `sessions` hasta 4 etiquetas.
- Tope **50 tareas** (las 50 más viejas por fecha; el resto, `truncated`); el JSON ya tiene tope de 128 KB.
- **Caché**: `TaskCache { at, docs }` de 5 s en `Caches`, como proveedores y diffs. Se acepta la lectura extra de `observe_with_status` en el mismo build: son archivos de kilobytes y el poll es de 5 s.
- Las tareas se muestran **aunque el daemon no responda** (`daemon.ok: false`): son archivos, no sesiones. Es la única sección que sobrevive a un daemon caído y eso se dice en la UI.
- Nada de `spec`, `understanding` ni rutas: la lista es un índice; el detalle es el Markdown o `harpe tasks show`.

### 2. Vínculo con sesiones: el que ya existe, expuesto

`routing::View` suma `task: Option<String>` y `source: Option<String>` (`worktree`/`project`), tomados de `Size::Known`. Con eso el server arma el mapa inverso tarea → sesiones de la corrida:

- delegado: la tarea del audit de su worktree;
- humano: sólo si es la única tarea abierta del proyecto (`source: project`);
- sin dato: ninguna sesión.

No hay heurísticas nuevas: si la tarea no está enlazada, la fila dice `sin sesión` y no hay botón. Si hay varias sesiones, la fila muestra hasta 4 y un `ir` por cada una.

### 3. UI

- Sección **Tareas** en la columna derecha, debajo de la bandeja: contadores `3 abiertas · 5 cerradas`, filtro `abiertas | cerradas | todas` (persistido en `harpe.home.v1.tasks`), orden por fecha ascendente dentro del filtro.
- Fila: `title · abierta · hace 2d · 3 pendientes · <sesión>`, con `ir` cuando hay vínculo.
- Vacío: `sin tareas` y una línea `se crean con harpe tasks plan` (CLI, sin RPC).
- **Móvil**: quinta pestaña `tareas` (`data-tab="tasks"`), la misma sección por CSS; cinco pestañas de ~68 px entran a 390 px. El orden de las pestañas: proyectos, terminal, evidencia, bandeja, tareas.
- El paso del workflow no se duplica acá: ya está en la bandeja y en la ficha de la sesión; la fila de tarea sólo enlaza.

### 4. Permisos y acciones

Sólo lectura. Crear, mover o cerrar tareas es CLI (`harpe tasks plan/update`) y no hay RPC; no se inventa uno. No hay `--allow-*` involucrado: la sección no escribe. El detalle completo sigue en `harpe tasks show <id>`.

## Alcance explícito

- Sin endpoint nuevo: `tasks` va en `/api/state`.
- Sin escritura de tareas desde la web; sin crear, cerrar ni mover.
- Sin estados `review`/`blocked`: no existen en el modelo; los estados son por sesión.
- Sin tocar `/config`, `bots.json`, esquemas, daemon ni protocolo (sólo dos campos aditivos en `routing::View` y uno en `State`).
- Sin dependencias nuevas (la edad se calcula con la fecha y `SystemTime`).
- Sin tareas fuera del proyecto servido: sólo `.harpe/tasks` del `--dir`.

## Tests

Unitarios (`serve/tasks.rs` o `state`, lib de `harpe-tui`, +5):
1. Parseo de dos documentos: abierta con 3 pendientes y cerrada con placeholder; `open` correcto y `pending` bien contado.
2. Orden por fecha ascendente y tope 50 con `truncated`.
3. `age_days` con fecha de hoy, de hace 2 días y una fecha inválida (`null`, sin pánico).
4. Mapa inverso: sesión delegada con `task` en el audit → una etiqueta; humano con única tarea abierta → una; dos sesiones con la misma tarea → dos; sin `task` → ninguna.
5. `TaskCache`: segunda llamada dentro de 5 s no vuelve a leer (se comprueba con un archivo borrado entre llamadas).

HTTP (`tests/serve.rs`, +3):
6. `/api/state` con `.harpe/tasks` reales trae `tasks` con abiertas/cerradas y `sessions` enlazadas; sin token 401.
7. Con el daemon caído, `/api/state` responde 200, `daemon.ok:false` y `tasks` **sí** aparece.
8. Un archivo de tarea corrupto no rompe el JSON: esa tarea se omite y el resto se lista (aviso acotado en `partial_reason`).

UI (`tests/home_ui.rs`, +3):
9. La sección muestra contadores y filas; el filtro `abiertas` oculta las cerradas y persiste tras recargar.
10. `sin tareas` con la CLI sugerida; el `ir` de una tarea activa la pestaña de su sesión.
11. A 390 px, la quinta pestaña `tareas` se ve sin scroll horizontal; la bandeja y el árbol siguen igual.

Targets: **159 hoy → 159**. Sin archivo nuevo.

## Verificación (Windows, PTY real)

1. `cargo test -p harpe-tui --test serve --test home_ui` y `target/verify-all.ps1` en 159.
2. Dos tareas: una abierta con pendientes y una cerrada. `/api/state` las lista con `open` y `age_days`; la home muestra `1 abierta · 1 cerrada`.
3. Filtro `cerradas`: sólo la segunda; recargar conserva el filtro.
4. Delegado con tarea en el audit: la tarea muestra su etiqueta y `ir` abre esa pestaña; una tarea sin vínculo dice `sin sesión`.
5. Daemon apagado: la home avisa `daemon no responde` y **las tareas siguen listadas**.
6. Archivo de tarea roto a mano: el resto se lista y la sección no rompe.
7. 390 px: quinta pestaña usable, sin scroll horizontal.

## Consecuencias

- El trabajo en curso se ve donde se trabaja, con su edad y su vínculo real con las sesiones; no hay que abrir `harpe tasks list`.
- El vínculo es el que ya existía en `routing` (audit o única tarea abierta), ahora expuesto; no se agregan heurísticas frágiles.
- Las tareas son lo único que sobrevive a un daemon caído, porque son archivos; la UI lo aclara en vez de mostrar una sección vacía sin explicación.
- Sin RPC no hay acciones: la sección enlaza a la CLI, igual que la bandeja con el acuse en 0179.
- Queda fuera, explícito: crear/cerrar/mover tareas desde la web, estados por tarea que el modelo no tiene, y tareas de otros proyectos.
