# 0190 — Buscar en el cockpit: nombre y contenido del proyecto

Fecha: 2026-12-10
Estado: propuesta (diseño; sin implementar)

Base: `cba2803` (0.25.0 publicada).

## Contexto

La home navega el árbol a mano: `/api/projects`, `/api/files` y `/api/file` (500 entradas por directorio, 256 KiB por archivo, `.git` y alias ocultos, sin symlinks). Para **encontrar** algo —un símbolo, una función, un archivo— hay que abrir carpetas una por una. La TUI tampoco ayuda: su `/` busca dentro del emulador de un panel, no en los archivos del proyecto, y `serve/diff` es git.

Medido antes de proponer, con un recorrido real de este repo (Windows, release, sin `.git`/`.harpe`/`target`, sin symlinks, archivos ≤ 256 KiB, búsqueda ASCII-insensible):

- **572 archivos, 4,8 MB**; 368 líneas con la palabra buscada.
- Recorrido completo leyendo y buscando: **120 ms la primera vez, 36–37 ms con la caché del sistema tibia**.

La búsqueda de contenido entra de sobra en un presupuesto propio; el costo es I/O, no CPU. No hace falta `ripgrep` ni una dependencia: un recorrido con `std::fs` alcanza.

## Decisión

### 1. `GET /api/search?project=<id>&q=<texto>` (sólo lectura)

Respuesta nueva `harpe-search/v1`:

```json
{
  "schema": "harpe-search/v1",
  "project": "a1b2c3d4e5f6",
  "q": "receipts",
  "files": [
    { "path": "crates/harpe-tui/src/serve/receipts.rs", "name": true,
      "lines": [ { "line": 181, "text": "pub fn list(dir: &Path, now: SystemTime) -> List {" } ] }
  ],
  "scanned": { "files": 572, "bytes": 5033164 },
  "truncated": false,
  "deadline": false,
  "error": null
}
```

- `project` se valida contra los proyectos del `serve` (como `/api/files`); **nunca** una ruta del cliente. `q` se recorta, se exige de 2 a 120 caracteres y se rechazan controles; sin `q` o sin proyecto → 400, proyecto desconocido → 404.
- Búsqueda **por nombre** (la ruta relativa contiene `q`) y por **contenido** (cada línea que contiene `q`), agrupada por archivo, con la línea real. ASCII-insensible (`eq_ignore_ascii_case` por bytes) y exacta para no-ASCII; sin regex del usuario. Resultados ordenados por ruta para que sean deterministas.
- **Exclusiones** por nombre, en cualquier nivel: `.git` (y alias tipo `.GIT`/`GIT~1`, con la misma comparación canónica que el listado), `.harpe`, `target` y `node_modules`. Sin seguir symlinks ni junctions (se mira `symlink_metadata` y se saltean los reparse points); archivos > `MAX_FILE` (256 KiB) y binarios (NUL o no UTF-8) se saltean. No se parsea `.gitignore`: la lista es corta y declarada.
- **Topes duros y honestos**: `MAX_SCANNED_FILES = 2_000`, `MAX_SCANNED_BYTES = 16 MiB`, `MAX_RESULTS = 200` líneas, `MAX_RESULT_FILES = 50`, 200 caracteres por línea (con `…`), 300 por ruta, respuesta ≤ 128 KB, presupuesto `SEARCH_DEADLINE_MS = 1_500`. Al cortarse, `truncated: true`; al vencer, `deadline: true`; en ambos casos se devuelve lo encontrado hasta ahí, nunca un 500.
- `scanned` cuenta archivos leídos y bytes; la UI lo muestra en el vacío y en el aviso de recorte.

### 2. Recorrido: reusar el guard, no reimplementarlo

- Se parte del **root canónico** del proyecto (`projects::Project.root`); se reusan `projects::MAX_FILE`, `is_git_component` y `git_root` (se les sube la visibilidad a `pub(crate)`).
- No se llama `projects::resolve` por archivo: canonalizar cada uno costaría más que leerlo. El recorrido se protege con `symlink_metadata` (sin symlinks/junctions), la comparación canónica de directorios con `.git` (la misma del listado) y la lista de exclusión; no hay ninguna ruta que venga del cliente.
- Sin dependencias nuevas: `std::fs`, `std::time`, `serde`. El handler corre en `spawn_blocking` (hasta 1,5 s) y no toca el worker async.

### 3. Caché corta, mutex propio

`search::Cache` por `(project id, q recortado)`, `REFRESH = 5 s`, `CACHE_ENTRIES = 16`, en `App` con mutex propio (como git y diff): un pedido lento no bloquea `/api/state` ni el visor. Se cachea la respuesta ya recortada (≤ 128 KB).

### 4. UI: buscar en la columna de proyectos

- Caja de búsqueda en el bloque `proyectos`, arriba del árbol, con el placeholder del **proyecto activo** (`store.project`, el que abre el `+` y el árbol); si no hay activo y hay un solo proyecto, se usa ese; si no, `elegí un proyecto en el árbol`. El endpoint nunca adivina: el id sale de la UI.
- `Enter` busca; `Esc` limpia y cierra; sin búsqueda en vivo (evita una request por tecla). Resultados agrupados por archivo: la ruta (clic abre el archivo) y cada `L: texto` (clic abre el archivo **en esa línea**).
- El visor no necesita refactor: `openFile(project, path, line)` agrega `data-line` a cada fila, hace `scrollIntoView({block:"center"})` sobre la línea y la resalta. Si el archivo cambió desde la búsqueda, la línea puede caer corrida: no se revalida (se abre lo que hay).
- `sin resultados` con `N archivos · M KB` recorridos; `recortado` o `se acabó el tiempo` con el aviso; a 390 px la caja, la lista y el modal scrollean dentro de la columna, sin scroll horizontal de página.
- **Atajo `/`**: se suma a la tabla de 0186 (`home.rs`): `{key: "/", label: "buscar en el proyecto activo", action: "search"}`; la JS enfoca la caja. El guardián de 0186 ya se aparta si el foco está en la terminal o en un `input`, así que `/` dentro del terminal va al PTY y dentro de la caja escribe. La ayuda se genera del mismo mapa, sin deriva.
- Al cambiar de proyecto activo se limpian los resultados (son de otro proyecto).

## Tests

Unitarios (`serve/search.rs`, nuevo módulo de la lib de `harpe-tui`, +6):
1. Nombre y contenido: un archivo cuyo nombre coincide y otro cuyo contenido coincide (mayúsculas y minúsculas), agrupados, con líneas reales y `name` correcto.
2. Exclusiones: `.git`, `.GIT`, `.harpe`, `target`, `node_modules`, un symlink que sale del root, un binario (NUL), un no-UTF-8 y un archivo > 256 KiB no aparecen; el resto sí.
3. Topes: `MAX_RESULTS`/`MAX_RESULT_FILES`/`MAX_SCANNED_FILES`/`MAX_SCANNED_BYTES` marcan `truncated`; una línea de 400 caracteres se corta a 200 con `…`; una ruta larga a 300.
4. Deadline: con un `started` en el pasado, devuelve lo que haya con `deadline: true`, sin pánico y sin recorrer todo.
5. Caché: segunda llamada dentro de 5 s no vuelve a recorrer (contador de corridas); después de `REFRESH`, sí.
6. Validación: `q` vacío/1 carácter/>120/controles → error; un `q` no-ASCII no rompe y compara exacto.

HTTP (`tests/serve.rs`, +3):
7. 401 sin token; 400 sin `q`/`project`; 404 proyecto desconocido; 200 con resultados para un proyecto temporal; el cuerpo no contiene la ruta absoluta del temporal ni el token; `POST` → 405.
8. Un nombre coincide y una línea coincide; `.git` y `target` no aparecen; `scanned`/`truncated`/`deadline` presentes; `/api/state` sigue en 200 y sin cambios.
9. Proyecto sin coincidencias → 200 con `files: []` y `scanned` (vacío honesto, no 404).

UI (`tests/home_ui.rs`, +3):
10. Un archivo con una marca: `/` enfoca la caja, se escribe la marca y `Enter`; el resultado muestra `ruta` y `L: texto`; clic en la línea abre el visor en esa línea, resaltada.
11. `Esc` limpia y cierra; un proyecto sin coincidencias muestra `sin resultados` con el conteo; con el terminal enfocado, `/` no enfoca la caja (guard de 0186).
12. A 390 px la caja, los resultados y el visor scrollean dentro de la columna, sin scroll horizontal de página.

Actualización de 0186 (`home.rs`): la tabla pasa de 10 a 11 filas y `ACTIONS` suma `"search"`; el test de claves espera `/` y el boot lo publica. Sin tests nuevos ahí.

Targets: **159 hoy → 159**. Módulo nuevo en la lib y tests en `serve.rs`/`home_ui.rs`; no hay archivo de test nuevo.

## Verificación manual (Windows, PTY real)

1. `cargo test -p harpe-tui --lib serve::search` + `cargo test -p harpe-tui --test serve --test home_ui` y `target/verify-all.ps1` en 159.
2. En este repo, buscar `receipts`: resultados en varios archivos, `L:` real, abrir uno en la línea; medir el endpoint (~40–120 ms) contra los 1,5 s de presupuesto.
3. Un proyecto con `.git`, `target` y `node_modules`: esos contenidos no aparecen; un binario y un archivo grande tampoco; un symlink a fuera se saltea.
4. Un `q` de una sola letra o vacío → 400; sin token 401; `POST` 405; proyecto desconocido 404.
5. `/` con el foco en la página enfoca la caja; con el terminal enfocado escribe `/` en el PTY. `Enter` busca, `Esc` limpia. La ayuda lista `/`.
6. Un repo con más de 2.000 archivos o 16 MB: `truncated` y `scanned` dicen dónde se cortó; `/api/state` no se marca `partial` por la búsqueda.
7. 390 y 720 px: caja, resultados y visor sin scroll horizontal; 0177–0189 sin regresiones.

## Alcance explícito

- Sin escritura, sin reemplazo, sin edición ni "abrir en el editor": sólo encontrar y abrir en el visor.
- Sin regex, sin filtros por tipo, sin ranking; orden por ruta.
- Sin búsqueda entre proyectos ni en `/terminal`, `/workspace`, `/projects` o `/config`: vive en la home.
- Sin `.gitignore` propio (lista corta declarada); sin `.harpe` (las tareas ya tienen su bloque); sin seguir symlinks.
- Sin tocar `/api/state`, daemon, protocolo, `/config`, `bots.json`, esquemas ni flags; sin dependencias nuevas.

## Compatibilidad

- **Endpoint nuevo** `harpe-search/v1`; `/api/state` no cambia (`harpe-web/v1` intacto).
- La tabla de atajos de 0186 suma una fila; el boot y la ayuda se generan del mismo dato, así que no hay deriva; el test que cuenta filas se actualiza.
- Sin daemon ni protocolo: los archivos son del proyecto del `serve`, y el endpoint funciona con el daemon caído.
- Sin flags: leer no requiere `--allow-*`; el guard y el token existentes cubren el endpoint. Misma exposición que `/api/file` (token, sin HTML).

## Consecuencias

- Se puede encontrar un símbolo o un archivo sin recorrer carpetas; el resultado abre en la línea y se lee en el visor que ya existe.
- El costo medido (36–120 ms en 4,8 MB) deja margen; los topes y los 1,5 s acotan repos grandes con un aviso honesto, y la búsqueda no entra al poll.
- El guardián de teclado de 0186 sigue intacto: `/` no roba teclas al terminal ni a los campos.
- Queda fuera, explícito: regex, reemplazo, `.gitignore`, búsqueda global, ranking y cualquier escritura.
