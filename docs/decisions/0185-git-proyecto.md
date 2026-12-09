# 0185 — Estado git por proyecto en la home

Fecha: 2026-12-08
Estado: propuesta (diseño; sin implementar)

## Contexto

La home ya muestra proyectos, sesiones con su proyecto durable y nombre, terminales, bandeja, RDD y tareas. Para trabajar sin salir falta lo primero que se mira al abrir una carpeta: **en qué rama está y si tiene cambios**. Hoy sólo hay un diff resumido por sesión (conteo de archivos y líneas), sin rama y sin delante/detrás.

Medido antes de decidir, en esta máquina (Windows, este repo, índice tibio, tres corridas): `git --no-optional-locks status --porcelain=v2 --branch --untracked-files=normal` tarda **94–140 ms**. El presupuesto de `/api/state` es de **700 ms por sección y 900 ms total**, y ya lo gastan el diff por sesión y el routing. Con dos proyectos (~200–280 ms) entra; con ocho (~0,8–1,1 s) no entra y marcaría `partial` el estado entero, perdiendo el diff y el routing. Por eso el estado git **no va en `/api/state`**: va en un endpoint propio, para que un repo lento no degrade nada más.

Investigación:

- **No hay cálculo reutilizable de rama/estado.** `serve/diff.rs` y `diff.rs` (mux) corren `status --porcelain=v1` y `diff --numstat` para contar archivos; ninguno lee `--branch`, y `harpe-delegate` sólo usa `worktree list --porcelain`. La rama, `ahead`/`behind` y el conteo por proyecto salen de **una** llamada `git status --porcelain=v2 --branch` por root.
- **Es sólo lectura.** Nada de `fetch`, `pull`, `checkout` ni escritura del índice: `--no-optional-locks` y `GIT_OPTIONAL_LOCKS=0`, como el diff existente.
- **No hay que exponer remotos ni rutas.** Del formato v2 se leen sólo `branch.head` y `branch.ab`; el upstream y la URL del remoto no se parsean ni se devuelven. Los errores son frases fijas, nunca `stderr`, que puede traer rutas.

## Decisión

### 1. Endpoint propio `GET /api/git` (no `/api/state`)

Respuesta `harpe-git/v1`, autenticada por el guard existente (cookie o `Bearer`), sólo lectura:

```json
{
  "schema": "harpe-git/v1",
  "generated_at": 1765230000,
  "truncated": false,
  "partial": false,
  "projects": [
    { "id": "a1b2c3d4e5f6", "branch": "master", "dirty": true, "changed": 3,
      "ahead": 0, "behind": 0, "truncated": false, "error": null },
    { "id": "c3d4e5f6a7b8", "branch": null, "dirty": false, "changed": 0,
      "ahead": null, "behind": null, "truncated": false, "error": "no repo" }
  ]
}
```

- Una fila por proyecto de la corrida (`app.projects`), en el mismo orden del árbol: primero `--project`, después el root de `--dir`, después los worktrees que aportan las sesiones. La UI mapea por `id`.
- `branch` es `branch.head`; `(detached)` se devuelve como `"detached"`. `ahead`/`behind` salen de `branch.ab` y son `null` sin upstream.
- `changed` cuenta registros `1`, `2` y `u` más las entradas `?` (sin seguimiento); `!` (ignorados) no cuenta. Con `--untracked-files=normal` un directorio sin seguimiento cuenta como **una** entrada: por eso la UI dice «cambios», no «archivos». Tope `999` por fila con `truncated: true`.
- `error` es una de `no repo`, `sin git`, `git` (falló) o `deadline`; con error, `branch` es `null` y los conteos quedan en cero. `git` no instalado ≠ no repo: se distinguen sin devolver el mensaje de git.
- **Tope `MAX_PROJECTS = 8`** por respuesta, con `truncated: true` si hay más. Ocho es lo que entra en el presupuesto medido; los proyectos siguientes siguen en el árbol, sin línea de git. No hay paginación: es un resumen, no un inventario.

### 2. Caché y tiempo acotado

- Caché propia `Cache { entries: HashMap<PathBuf, (Instant, ProjectGit)>, order }`, `REFRESH = 5 s`, `CACHE_ENTRIES = 16`, por root canónico, igual que el diff. Va en `App` con su **propio mutex**, no dentro de `Caches`: si compartiera el lock con `/api/state`, un `/api/git` lento bloquearía el poll principal.
- **Presupuesto total `BUDGET_MS = 1200`.** Antes de cada proyecto se comprueba el tiempo; lo que no entra se devuelve con `error: "deadline"` y `partial: true`. La respuesta siempre es 200: nunca se corta el JSON.
- **Tiempo máximo por repo `GIT_TIMEOUT_MS = 800`**, con hilo lector y `kill`: `Command::spawn` con stdout/stderr por pipe, un hilo parsea el stdout en streaming y manda el resultado por canal; el hilo principal espera con `recv_timeout(lo que quede del presupuesto)` y, si vence, mata el proceso y reapea. Sin dependencias nuevas (`std::process`, `std::sync::mpsc`, `std::thread`). Un repo patológico se corta en menos de un segundo y no arrastra al resto.
- La página lo pide al cargar y **cada 15 s** (el poll de `/api/state` sigue en 5 s). La caché de 5 s cubre varias pestañas y recargas; el intervalo de 15 s evita correr git de más.

### 3. UI, sin mover el layout

- En el árbol, cada proyecto suma una línea muda dentro de su botón: `rama · limpio`, `rama · 3 cambios`, y `· ↑2 ↓1` sólo con valores distintos de cero (con `title` en palabras: «2 por delante, 1 por detrás»). `detached · …` cuando corresponde.
- `no repo` no muestra nada (una carpeta común no es ruido); `sin git` y `deadline` muestran `sin git` y `sin dato`; `sin dato` se corrige solo en el próximo poll.
- La cabecera de la columna (`proyectos`) suma en la misma línea el estado del **proyecto activo** (`store.project`); sin proyecto activo, no muestra nada. No agrega alto ni mueve el árbol.
- Con `truncated`, una línea final discreta: `estado git: primeros 8 proyectos`.
- Sin pestaña nueva en móvil: vive en la pestaña `proyectos` que ya existe. El span usa `display: block`, `font-size` menor y `overflow-wrap: anywhere`, así una rama larga envuelve dentro del botón y no aparece scroll horizontal a 390 px.
- Si `/api/git` falla (red, 401), se conserva la última línea conocida; si el servidor entero no responde, el banner de siempre ya lo dice.

### 4. Límites y seguridad

- Sin escritura de git: ni `fetch` ni `pull` ni `checkout`. `ahead`/`behind` son lo último que sabe el repo; la UI no promete frescura del remoto.
- Sin remotos, sin upstream, sin rutas y sin `stderr` en la respuesta: sólo rama, conteos y un error fijo.
- Sin tocar daemon, protocolo, `/config`, `bots.json`, esquemas ni flags; sin dependencias nuevas.
- El endpoint corre git sobre los roots que el `serve` ya conoce, en modo lectura, igual que el diff actual.

## Alcance explícito

- Sin estado git en `/api/state` (no entra en el presupuesto y un repo lento marcaría `partial` todo).
- Sin `git fetch` bajo demanda, ni botón de actualizar, ni `pull`.
- Sin detalle de archivos ni rutas: eso sigue en el diff por sesión y en `/projects`.
- Sin historial, sin log, sin ramas distintas de la actual, sin conteo exacto de archivos no seguidos.
- Sin nuevo tab móvil ni cambio de la estructura del árbol.
- Sin caché persistente: memoria del proceso, como el resto del `serve`.

## Tests

Unitarios (`serve/git.rs`, lib de `harpe-tui`, +7):
1. `parse_v2` limpio con `# branch.head master` y `# branch.ab +2 -1`: rama, `ahead 2`, `behind 1`, `changed 0`, `dirty false`.
2. Sucio: un `1`, un `2`, un `u` y dos `?` → `changed 5`, `dirty true`; un `!` no cuenta.
3. `(detached)` → `branch "detached"`; sin `branch.ab`, `ahead`/`behind` `null`.
4. Repo sin commits (`# branch.oid (initial)`, `# branch.head trunk`, sin upstream): rama `trunk`, delante/detrás `null`, conteos válidos.
5. Topes: 1.000 entradas `?` → `999` y `truncated`; rama de 200 caracteres → 80 y sin controles; rama vacía → `null` sin pánico.
6. `classify`: `fatal: not a git repository (or any of the parent directories)` → `no repo`; otro fallo → `git`; directorio temporal sin repo → `no repo`; ruta inexistente → error fijo, sin `stderr`.
7. Caché y presupuesto: segunda llamada dentro de 5 s no vuelve a correr git (contador de corridas) y devuelve lo mismo; después de `REFRESH` vuelve a correr; con el inicio en el pasado, todas las filas salen `deadline` y `partial true`; con 9 proyectos, `truncated true` y 8 filas.

HTTP (`tests/serve.rs`, +3):
8. `/api/git` sin token → 401; con token → 200, `schema`, una fila por proyecto; el repo temporal (con `git init`, rama `trunk`, un archivo modificado) trae `branch "trunk"`, `dirty true`, `changed 1`; la carpeta sin repo trae `error "no repo"`. El cuerpo no contiene la ruta temporal ni el token.
9. `POST /api/git` → 405 (sólo lectura).
10. `/api/state` sigue en 200 y sin clave `git` con el mismo harness después de llamar a `/api/git`; los campos de 0182/0183/0184 no cambian.

UI (`tests/home_ui.rs`, +3):
11. Dos proyectos, uno con `git init` en rama `trunk` y un archivo modificado, otro sin repo: el árbol muestra `trunk · 1 cambio` en el primero y ninguna línea de git en el segundo; el resto del árbol (abrir carpeta) sigue funcionando.
12. Proyecto activo: al abrir el repo, la cabecera `proyectos` muestra la misma línea; tras recargar (el `store` conserva `project`) sigue ahí.
13. A 390 px la línea de git envuelve dentro del botón, sin scroll horizontal; las pestañas y la bandeja de 0183 siguen igual.

Targets: **159 hoy → 159**. Módulo nuevo dentro de la lib de `harpe-tui`; tests en archivos existentes.

## Verificación (Windows, PTY real)

1. `cargo test -p harpe-tui --lib serve::git` + `cargo test -p harpe-tui --test serve --test home_ui` y `target/verify-all.ps1` en 159.
2. `harpe serve --token t --project C:\repoA --project C:\repoB`; A con cambios y B limpio: el árbol muestra `master · N cambios` y `master · limpio`; el activo se repite en la cabecera `proyectos`.
3. Un proyecto que no es repo no muestra línea de git y el árbol sigue navegable; un repo sin commits muestra su rama y `limpio`.
4. `curl -H 'Authorization: Bearer t' http://127.0.0.1:<port>/api/git` tarda bien por debajo del presupuesto y no incluye rutas, remotos ni `stderr`; sin token responde 401 y con `POST` 405.
5. `/api/state` sigue respondiendo con el diff y las tareas; el nuevo endpoint no lo marca `partial`.
6. Repo lento simulado: lanzar `serve` con un `git.cmd` de prueba primero en `PATH` que duerme; `/api/git` responde 200 en ~1 s con `deadline` en las filas afectadas y `/api/state` no se entera.
7. 390 y 720 px: la línea de git no produce scroll horizontal; árbol, sesiones y bandeja sin regresiones de 0182/0183/0184.

## Consecuencias

- Se ve la rama y si hay trabajo sin guardar sin abrir una terminal ni salir de la home, y el proyecto activo lo dice en la cabecera.
- El poll principal no paga el costo: el estado git tiene su propio endpoint, su caché y su presupuesto; un repo lento o roto no degrada el diff, el routing ni las tareas.
- `ahead`/`behind` no hace `fetch`: refleja lo último que el repo sabe. Quien quiera el remoto al día lo actualiza desde la terminal, como hasta ahora.
- Los no-repos no ensucian la vista; los fallos se dicen con una palabra (`sin git`, `sin dato`) y se corrigen en el próximo poll, sin inventar datos.
- Queda fuera, explícito: `fetch`/`pull`/`checkout`, detalle de archivos, historial, más de 8 proyectos por respuesta y cualquier escritura.
