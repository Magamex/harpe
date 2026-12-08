# 0182 — Sesiones en el proyecto elegido

Fecha: 2026-12-08
Estado: propuesta (diseño; sin implementar)

## Contexto

`/home` ya tiene árbol de proyectos, sesiones y bots, pero `POST /api/sessions` crea siempre en el **cwd del servidor**: `command_for(Shell)` devuelve `cwd: None` y el daemon usa su directorio. Con varios proyectos en el árbol no hay forma de abrir una terminal en el proyecto B, y los bots, aunque llevan `cwd` en `bots.json`, tampoco se pueden ubicar desde la página.

Dos hechos del código corrigen el planteo. **Los ids de proyecto sí son estables**: `projects::short_id` es FNV-1a del root canónico, así que el mismo proyecto da el mismo id entre corridas. Y **`SessionInfo` sólo trae `repo`/`worktree` para delegados**: una sesión humana no publica su `cwd`, así que el estado no puede decir a qué proyecto pertenece después de recargar. Lo segundo es el único límite real del alcance.

## Decisión

### 1. `project` en la creación, validado por id

`POST /api/sessions` acepta un campo opcional:

```json
{ "kind": "shell", "project": "a1b2c3d4e5f6a7b8" }
```

- El id se valida contra los proyectos **declarados** al servidor (`--project` y el root del propio `--dir`), no contra una ruta. Ruta, `..`, barra o id desconocido → 400 `proyecto desconocido`.
- **No** se aceptan los proyectos que sólo aparecen por una sesión (`sources: ["session:…"]`): son worktrees de delegados, y abrir una sesión humana ahí sería el caso de dos agentes en un mismo árbol que A1 descartó. El árbol puede seguir mostrándolos para navegar; el menú de creación no.
- Con `project`, el server resuelve el `cwd` de la sesión a ese root y lo pasa en `session.create` (el daemon ya lo acepta; no hay cambio de protocolo). Sin `project`, sigue el cwd actual.
- La respuesta suma `"project": "<id>"` para que la UI etiquete la pestaña sin esperar el poll.
- `kind: "bot"` con `project` → 400 `project no se combina con bot`: el `cwd` del bot es su declaración en `bots.json` y aceptar un proyecto lo pisaría en silencio. El bot sigue usando su `cwd`, y si no lo tiene, el root del servidor.

### 2. UI

- El `+` de nueva sesión usa el **proyecto activo** del árbol por defecto. Si hay más de un proyecto creable, el menú muestra `shell en <proyecto>` por cada uno (corto: nombre), más los bots. Ningún campo de ruta.
- La pestaña y la fila de sesión muestran `proyecto: <nombre>` cuando se conoce; si no, `sin proyecto`.
- El árbol no se mueve ni se reordena: sólo se marca cuál es el activo.

### 3. Atribución: mapa de la corrida, no daemon

- Al crear, el server guarda `session id → project id` en `App` (memoria del proceso) y lo devuelve en `/api/state` como `session.project` (aditivo).
- Para **delegados**, el proyecto se resuelve por `info.repo` comparado con los roots; funciona aunque el server se haya reiniciado.
- Para una sesión **humana** creada en otra corrida o por la CLI no hay dato: `project: null`, la UI dice `sin proyecto`. Es honesto y no inventa.
- La alternativa durable es agregar `cwd` a `SessionInfo` (un campo con `#[serde(default)]` y poblarlo al crear). Es un cambio de daemon que 0.18 no hace por la restricción del alcance; queda anotado como pieza siguiente si el dueño la quiere.

### 4. Permisos

Nada nuevo: `--allow-start` para crear. Sigue sin `command`, `argv`, `cwd` ni rutas del cliente; el único dato nuevo es un id que se valida.

## Alcance explícito

- No se mueven worktrees ni se crean proyectos desde la web.
- No se permite `project` con bots.
- No se aceptan proyectos que sólo existen por una sesión delegada.
- Sin cambios en `/config`, `bots.json`, esquemas, daemon ni protocolo.
- Sin flags nuevos, sin dependencias.
- Sin persistencia del proyecto de una sesión entre corridas (mapa en memoria + `repo` de delegados).

## Tests

Unitarios (`serve/home.rs`, lib de `harpe-tui`, +4):
1. `SessionKind::parse`: `{"kind":"shell","project":"abc"}` válido; `project` con `bot` → error; `project` no string o vacío → error; `cwd`/`command`/`argv` siguen prohibidos.
2. `resolve_project`: id de un root declarado → root; id de un proyecto sólo-sesión → `NoCreable`; id desconocido → `Unknown`; sin `project` → `None` (cwd actual).
3. `command_for` con proyecto devuelve `cwd = Some(root)` para shell y no cambia el comando.
4. `App.projects` conserva los `--project` de `ServeOptions` (no se recalcula por request).

HTTP (`tests/serve.rs`, +3):
5. `POST /api/sessions` con `project` válido → 200 `{id, project}`; con `project` desconocido → 400; con `project` sólo-sesión → 400; sin `--allow-start` → 403.
6. `project` con `kind:"bot"` → 400 y no se crea sesión.
7. `/api/state` muestra `project` para la sesión creada y `null` para una creada por la CLI; un delegado muestra el proyecto de su `repo`.

Operación (`tests/home_ops.rs`, +2), con daemon real:
8. Crear `shell` en el proyecto B y enviar `cd` (o `pwd`) por el WS: la salida contiene el root de B, no el del servidor.
9. Crear un `shell` sin `project`: la salida contiene el root del servidor (regresión de 0178).

UI (`tests/home_ui.rs`, +2):
10. Con dos proyectos, el `+` ofrece `shell en <proyecto>` para cada uno y el activo aparece primero; crear desde B abre la pestaña con `proyecto: B`.
11. Un proyecto sólo-sesión no aparece en el menú de creación; después de recargar, una sesión creada antes muestra `sin proyecto`.

Targets: **159 hoy → 159**. Sin archivo nuevo.

## Verificación (Windows, PTY real)

1. `cargo test -p harpe-tui --test serve --test home_ops --test home_ui` y `target/verify-all.ps1` en 159.
2. `harpe serve --token t --allow-start --project C:\repoA --project C:\repoB`; en `/home`, el `+` ofrece `shell en repoA` y `shell en repoB`; crear en B y comprobar que `cd` imprime `C:\repoB`.
3. Sin `--allow-start`: el menú está deshabilitado y el POST 403.
4. Un delegado del proyecto A: `project` en el estado es A (vía `repo`), y no aparece como destino de creación.
5. Recargar: las sesiones creadas antes muestran `sin proyecto`; las nuevas, su proyecto. Es el límite documentado.
6. Regresiones: crear shell sin `project` sigue en el root del servidor; bots siguen usando su `cwd`; 0179/0180/0181 sin cambios.

## Consecuencias

- Se puede trabajar en el proyecto que se está mirando sin abrir una terminal en otra carpeta ni tocar la CLI.
- El id de proyecto es estable y validado, así que la web no puede pedir una ruta arbitraria; el peor caso es un id desconocido, que es 400.
- La atribución es honesta pero parcial: mapa de la corrida y `repo` para delegados; una sesión humana vieja queda `sin proyecto` hasta que exista `cwd` en `SessionInfo`.
- `project` con bot se rechaza en vez de ignorarse: un bot con `cwd` declarado no debe cambiar de carpeta por un clic.
- Queda fuera, explícito: proyectos creados desde la web, mover worktrees, y persistir la atribución entre reinicios.
