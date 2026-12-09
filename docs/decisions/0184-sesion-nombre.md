# 0184 — Sesiones con nombre y proyecto durable

Fecha: 2026-12-08
Estado: propuesta (diseño; sin implementar)

## Contexto

0.18 abrió sesiones en el proyecto elegido, pero la atribución sesión→proyecto vive en un mapa en memoria de `serve` porque `SessionInfo` no publica el `cwd` de una sesión humana (0182 §3). Al reiniciar el servidor esas sesiones quedan `sin proyecto`. Además todas las pestañas se llaman igual (`cmd.exe` y un id de 8 caracteres), y con tres pestañas ya no se distingue cuál es cuál.

Investigación, con el código:

- **`spawn_in` ya recibe el `cwd`** y lo pasa al PTY, pero `SessionInner` no lo guarda y `info()` no lo publica. `session.create` ya acepta `cwd` (el daemon lo parsea) y `api_session_create` ya lo manda.
- **`SessionInfo` ya usa `#[serde(default)]`** en `pid`, `usage`, `delegated`, `worktree` y `repo`. Los clientes viejos ignoran campos extra (serde no niega desconocidos) y los nuevos toleran campos ausentes.
- **El protocolo es aditivo por construcción**: `session.list` es un arreglo y no lleva `protocol`; `session.create` responde un objeto al que `add_protocol` sólo le agrega una clave, y sus parámetros se leen clave por clave (`command`, `cols`, `rows`, `cwd`), ignorando las demás. `version_gate` rechaza sólo un `v` mayor; los clientes actuales mandan `v` ausente o 1. No hay que subir `PROTOCOL=1` ni tocar `harpe compat`.
- **La TUI ya deriva una etiqueta** del comando (`agents::label`, normalizada por `state::safe_label`) y la home muestra `label · id8 · proyecto`. No existe nombre de sesión en el daemon; `Tab.name`/`Workspace.name` del layout (0048) son los tabs del mux, otro concepto.
- **`Attribution` ya canonicaliza los roots** con `fs::canonicalize` y compara con el `repo` de los delegados. El mapa `created` de 0182 es lo único que cubre a las sesiones humanas.

0182 §3 decía que `SessionInfo` no podía publicar el `cwd`; esta pieza lo hace, así que esa frase deja de valer. El mapa `created` no se borra: pasa a ser respaldo para daemons viejos.

## Decisión

### 1. `cwd` y `title` en `SessionInfo` (aditivo)

```rust
#[serde(default)] pub cwd: Option<PathBuf>,
#[serde(default)] pub title: Option<String>,
```

- `spawn_in` y `create_in` reciben `title: Option<&str>`; `SessionInner` guarda `cwd` y `title`; `info()` los publica. `Session::spawn` y los paneles delegados pasan `None` (un delegado ya se reconoce por `delegated`/`worktree`).
- `session.create` lee `title` con el `optional_string` que ya existe para `token`; no hay campo nuevo obligatorio ni sanitización en el daemon (el daemon es local y confía en su cliente).
- El `cwd` guardado es el que recibió el PTY. Si es relativo (el protocolo lo permite), **no se usa para atribuir**: `None`. Atribuir un relativo contra el cwd del servidor sería adivinar, porque el hijo lo resolvió contra el cwd del daemon.
- Una sesión creada antes de esta pieza, o por un daemon viejo, devuelve `None` en ambos campos. No se inventa.

### 2. Atribución por `cwd`, durable

`Attribution::project_for` pasa a resolver en este orden:

1. `created` (mapa en memoria de 0182): cubre daemons viejos y roots que ya no existen;
2. `info.cwd` canónico, si es absoluto;
3. `info.repo` canónico (delegados).

La comparación con los roots es **por componentes**, no por texto, y gana el root más específico: `C:\repo\sub` antes que `C:\repo`, y `C:\repo2` nunca matchea `C:\repo`. `Path::starts_with` ya compara componentes, y el desempate es el root con más componentes. Un `cwd` inexistente o fuera de todo root da `None`. No se camina el disco más allá del `canonicalize`.

Con eso, el proyecto de una sesión humana sobrevive a reiniciar `serve` (el daemon sigue vivo y publica el `cwd`), a crear la sesión desde la CLI, y a una segunda corrida de `serve` sobre el mismo daemon. El estado expone sólo el **id** de proyecto: el `cwd` absoluto no viaja al navegador.

### 3. Nombre derivado, nunca texto del navegador

`home::title_for(kind, projects, cwd) -> Option<String>`:

- shell con proyecto → `shell · <nombre del proyecto>`;
- shell sin proyecto → `shell · <nombre de la carpeta del cwd>`, o `shell` si no hay carpeta;
- bot → `bot <id>`.

Se normaliza una sola vez (se descartan caracteres de control, se colapsan espacios, se recorta y se corta a 48 caracteres; vacío → `None`) y se vuelve a normalizar al armar la vista (`state::safe_title`), porque el título termina en el navegador. El cuerpo del POST sigue cerrado (`kind`, `id`, `project`): el navegador **no** manda `title`, y `title` en el cuerpo es 400 como cualquier campo desconocido. Los títulos pueden repetirse (`shell · b` dos veces); la identidad sigue siendo el id y el `id8` no se quita de la pestaña. No hay deduplicación ni renombrado.

La respuesta de `POST /api/sessions` suma `"title"` con el valor **devuelto por el daemon**, no con el derivado local: con un daemon viejo la respuesta y la vista coinciden en `null` y la pestaña no "pierde" el nombre al siguiente poll.

### 4. Home: nombre · comando · proyecto

- Pestaña: `<nombre> · <id8> · proyecto: <nombre>`; sin título, `<label> · <id8> · proyecto: …` (lo de hoy).
- Cabecera de terminal: `<nombre> · <label> · proyecto: <nombre> · <id8>`; sin título, `<label> · proyecto: … · <id8>`.
- Fila de sesión: `<nombre> · <estado> · proyecto: …`; los `aria-label` conservan el `id8`.
- Nombre = `title` normalizado si existe; si no, `label`. Nada de `null` visible.
- El `+` de creación no cambia: el proyecto se elige como en 0182 y el nombre lo pone el servidor.

### 5. Compatibilidad, en las dos direcciones

- **Cliente nuevo + daemon viejo**: `cwd` y `title` ausentes → `None`; la home sigue atribuyendo por el mapa y muestra `cmd.exe · id8`. Sin panics.
- **Cliente viejo + daemon nuevo**: el cliente ignora las claves nuevas; el `title` que manda el servidor nuevo al crear es ignorado por el daemon viejo y el servidor nuevo tolera que no vuelva (lo prueba el test con una estructura "vieja").
- `PROTOCOL` sigue en 1; `harpe compat` no cambia; no hay migración ni negociación nueva.
- El `cwd` que se serializa vino de JSON (UTF-8) o de un `worktree` ya publicado, así que no agrega un riesgo de serialización distinto del que ya tienen `repo`/`worktree`.

### 6. Lo que no cambia

Tope de 3 pestañas, `/config`, `bots.json`, esquemas, `/api/state` en lo demás, flags, dependencias. El mux (TUI) sigue usando su etiqueta derivada del comando: llevar el título a la barra lateral es otra pieza.

## Alcance explícito

- Sin `session.rename` ni renombrado desde la web: no hay RPC y no se inventa.
- Sin título libre del navegador; el nombre lo deriva el servidor.
- Sin título para delegados (se reconocen por `delegated`); sin deduplicar nombres.
- Sin persistencia propia del `serve` (nada de archivo de estado): el daemon es la fuente.
- Sin `cwd` en `/api/state`; sólo el id de proyecto.
- Sin cambios en el mux, en `/config`, en `bots.json`, en esquemas ni en el protocolo.
- Sin dependencias nuevas.

## Tests

Unitarios (`harpe-server/src/session.rs`, lib, +3):
1. `create_in` con `cwd` y `title` los publica en `info`; `spawn` (sin ellos) publica `None`/`None`.
2. Compatibilidad de entrada: un JSON con la forma vieja (sin `cwd`/`title`) deserializa con `None`; con ellos, ida y vuelta exacta.
3. Compatibilidad de salida: serializar un `SessionInfo` nuevo y deserializarlo con una estructura "vieja" (campos de antes) funciona: los clientes viejos ignoran lo nuevo.

Unitarios (`harpe-tui/src/serve/home.rs`, lib, +4):
4. `title_for`: shell con proyecto → `shell · <nombre>`; sin proyecto → `shell · <carpeta>`; carpeta sin nombre → `shell`; bot → `bot <id>`.
5. Normalización: controles y saltos fuera, espacios colapsados, tope 48, vacío → `None`.
6. Usa el **nombre** del proyecto, no el id, y nunca la ruta ni el comando.
7. `SessionKind::parse` sigue cerrado: `title` en el cuerpo → error (igual que `command`, `argv`, `cwd`).

Unitarios (`harpe-tui/src/serve/state.rs`, lib, +4):
8. Atribución sólo por `cwd`, con el mapa `created` vacío (simula reinicio de `serve`) → proyecto correcto.
9. Roots anidados: gana el más específico; `C:\repo2` no cae en `C:\repo`; fuera de todo root → `None`; `cwd` relativo o inexistente → `None`.
10. Delegado: su `cwd` (worktree) no matchea y cae a `repo`; el proyecto sale igual.
11. `safe_title` en la vista: título con controles/ESC se limpia, 48 de tope, vacío → `None`.

HTTP (`tests/serve.rs`, +2):
12. Crear un shell en el proyecto B → 200 `{id, project, title: "shell · b"}`; `/api/state` muestra ese `title` y ese `project`; sin título (creado por el cliente directo) `title: null`, sin texto `null` en la vista.
13. Un delegado muestra `project` por su `repo` y `title: null`.

Operación (`tests/home_ops.rs`, +1):
14. Crear un shell en B con un `serve`; arrancar un **segundo** `serve` sobre el mismo daemon (mapa `created` vacío) y leer `/api/state` ahí: el proyecto sigue siendo B, atribuido por `cwd`.

UI (`tests/home_ui.rs`, +3):
15. Crear en B: la pestaña y la cabecera muestran `shell · b` (con `cmd.exe` como comando), no sólo `cmd.exe · id8`.
16. Una sesión creada por la CLI en el root del proyecto muestra su proyecto (el test de 0182 que esperaba `sin proyecto` se actualiza: ahora **sí** se sabe); una sesión en una carpeta fuera de todo proyecto sigue `sin proyecto` y cae a `cmd.exe · id8`.
17. A 390 px siguen entrando las tres pestañas sin scroll horizontal; bandeja y árbol sin cambios.

Targets: **159 hoy → 159**. Todos los tests caen en archivos existentes.

## Verificación (Windows, PTY real)

1. `cargo test -p harpe-server --lib session` + `cargo test -p harpe-tui --test serve --test home_ops --test home_ui` y `target/verify-all.ps1` en 159.
2. `harpe serve --token t --allow-start --project C:\repoA --project C:\repoB`; crear un shell en B: la pestaña dice `shell · repoB`, la cabecera `shell · repoB · cmd.exe · proyecto: repoB · <id8>`.
3. Matar sólo `serve`, dejando el daemon, y volver a arrancarlo con los mismos `--project`: la sesión sigue en B, sin mapa en memoria (la prueba de fuego de la pieza).
4. Crear un shell en B y otro en B: los dos `shell · repoB`, `id8` distintos; es lo esperado, no un bug.
5. Un shell creado con la CLI del daemon en el root del proyecto muestra su proyecto; uno en `%TEMP%` fuera de todo proyecto queda `sin proyecto`.
6. Compatibilidad: con el binario de `v0.18.0` (worktree temporal fuera del repo) como daemon y el `serve` nuevo, la página funciona, `sin proyecto`, `cmd.exe · id8`, sin panics; con el `serve` viejo y el daemon nuevo, la página funciona y `harpe compat` sigue diciendo protocolo 1.
7. `cwd` relativo por un cliente crudo (`session.create` con `"cwd": "."`): `sin proyecto` y `title: null`.
8. 390 y 720 px: tres pestañas, sin scroll horizontal; bots y delegados como en 0182; tareas de 0183 sin regresiones.

## Consecuencias

- El proyecto de una sesión humana deja de depender de la memoria del `serve`: sobrevive a reinicios, a la CLI y a una segunda corrida. El mapa de 0182 queda como respaldo, no como fuente.
- Las pestañas se distinguen por nombre y no sólo por comando; el `id8` sigue ahí porque los nombres se repiten.
- El nombre lo pone el servidor: el navegador no puede inyectar texto en la barra ni en la cabecera, y lo que llega se normaliza dos veces.
- Con un daemon viejo la página degrada a lo de hoy, sin errores: es compatibilidad aditiva de verdad, no una promesa.
- Queda fuera, explícito: renombrar sesiones, nombres libres, títulos para delegados, el título en el mux y persistir estado propio del `serve`.
