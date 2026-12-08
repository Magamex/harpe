# 0178 — Home operativa

Fecha: 2026-12-08
Estado: propuesta (diseño; sin implementar)

## Contexto

0177 dejó `/home` como cockpit de lectura: árbol, sesiones, una terminal y evidencia. Para trabajar de verdad desde ahí falta lo que hoy obliga a saltar: abrir más de una sesión, crear una nueva y cerrarla. El daemon ya lo permite (`session.new`, `session.close`), y la home ya tiene `capabilities` y el cliente `HarpeTerminal`.

Tres límites reales del código mandan el diseño. El daemon **no** sabe que una sesión la lanzó un bot (no hay registro bot→sesión) y **no** existe un stop de bot. La conexión WS es una por pestaña visible; el tope global es 8 y 2 por sesión. Y el cierre de un panel delegado exige su token y `approve`.

## Decisión

### 1. Hasta tres pestañas internas, no capas

- La home gana una tira de pestañas: máximo **3**, `harpe.home.v1` guarda `tabs: [sessionId]` y `active`.
- **Una sola conexión viva**: al cambiar de pestaña se cierra el WebSocket anterior y se abre el nuevo; la pestaña oculta no reconecta. El contenido vuelve por el snapshot del daemon (hasta su scrollback), no por estado local.
- `HarpeTerminal` se reusa tal cual; no hay cliente nuevo.
- Indicador por pestaña: `viva` / `cerrada` según `/api/state`; una cerrada se puede quitar con `×` sin tocar el daemon.
- Las capas flotantes siguen siendo de `/workspace`. La home no las incorpora: tres pestañas son operativas; seis capas ya tienen su página.

### 2. Crear sesión: dos orígenes declarados, ningún texto libre

`POST /api/sessions`, cuerpo **cerrado**:

```json
{ "kind": "shell" }
{ "kind": "bot", "id": "reviewer" }
```

- `shell`: el server resuelve el comando por plataforma (`cmd.exe /K` en Windows; `$SHELL` o `/bin/sh` en Unix). No se acepta `command`, `cwd` ni ningún otro campo: un campo libre sería ejecución remota de comandos con pasos extra.
- `bot`: se resuelve el comando y `cwd` desde `bots.json`, igual que `POST /api/bots/<id>/start`. Si el id no existe, 404.
- Requiere `--allow-start`. Sin el flag, 403 con `start disabled · reiniciá con --allow-start` (el mismo texto que ya usa bots).
- Respuesta `{ "id": "…" }`; la home abre una pestaña con esa sesión y la deja activa. Si ya hay 3, la sesión se crea y se avisa `3 pestañas: cerrá una para verla` —crear y ver son cosas distintas—.

### 3. Cerrar sesión: `session.close`, mismo flag

`POST /api/sessions/<id>/close` → `session.close` del daemon.

- Panel humano: `token: null`, `approve: false`, como el CLI.
- Panel delegado: se usa el token de `--panel-token` para ese id y `approve: true`; el clic es la aprobación explícita. Sin token en memoria, 403 `requiere token del panel`.
- Gate: `--allow-start`. **Se amplía su significado** de «iniciar» a «iniciar y cerrar sesiones y bots», y se actualiza la ayuda del flag y el README. No se agrega `--allow-close`: serían dos flags para la misma capacidad (operar procesos) y la alternativa —dejar cerrar sin flag— es peor.
- Cerrar una sesión no borra su pestaña: la pestaña queda `cerrada` hasta que la persona la quita, para que el `exit` no sorprenda.

### 4. Bots: iniciar y cerrar su sesión; sin stop ni restart inventados

- `iniciar` (existente) devuelve el id y la home lo abre en pestaña; desde ahí, `cerrar sesión` es el cierre genérico.
- **No hay** `POST /api/bots/<id>/stop` ni `restart`: el server no registra qué sesión lanzó cada bot, y un registro en memoria se perdería al reiniciar. «Reiniciar» es iniciar otra vez.
- Queda documentado como límite, no como olvido.

### 5. Árbol: elegir, abrir y copiar

- Elegir el proyecto activo (persistido en `harpe.home.v1.project`) y refrescar el árbol.
- Abrir un archivo en el visor existente (`/api/file`, tope 256 KiB).
- `copiar ruta` con `navigator.clipboard` en un gesto del usuario.
- Nada de renombrar, crear ni borrar archivos: la home no escribe.

### 6. Permisos, sin flags nuevos

`--allow-start` para crear y cerrar; `--allow-input` para tipear; `--allow-resize` para redimensionar. `capabilities` ya viaja en `/api/state` y la home ya deshabilita con eso. CSP de `/home` sigue estricta; el CSS de las pestañas es propio, sin estilos inline.

## Alcance explícito

- No se tocan `/config`, `/terminal`, `/workspace`, `/projects`, `bots.json` ni los esquemas.
- Sin daemon ni protocolo nuevos: se usan `session.new` y `session.close` como están.
- Sin texto libre para comandos, sin `cwd` en el request, sin variables.
- Sin stop/restart de bot, sin registro bot→sesión, sin persistencia de terminales: solo ids de pestaña y reconexión por snapshot.
- Sin multi-usuario, sin adjuntar sesiones de otro daemon, sin TLS/remoto.
- Sin capas flotantes en la home.

## Tests

Unitarios (`serve/home.rs`, lib de `harpe-tui`, +3):
1. `SessionKind::parse`: `shell` y `bot` con id válido; `bot` sin id, `kind` desconocido y cualquier campo extra (`command`, `cwd`) → inválido.
2. `command_for(Shell)` devuelve `cmd.exe /K` en Windows y el shell de Unix; `command_for(Bot)` usa el comando de `bots.json`.
3. `Capabilities` sigue reflejando los cuatro flags (sin cambios) y la home no necesita uno nuevo.

HTTP (`tests/serve.rs`, mismo target, +4):
4. `POST /api/sessions` sin `--allow-start` → 403; con el flag → 200 `{id}` y la sesión aparece en `/api/state`.
5. Cuerpo con `command` o `kind` desconocido → 400; `bot` inexistente → 404.
6. `POST /api/sessions/<id>/close` → 200 y la sesión deja de estar viva; id desconocido → 404.
7. Cerrar un delegado sin `--panel-token` → 403; con token → 200.

Nuevo `tests/home_ops.rs` (**target 159**, +3), con daemon y `serve` reales:
8. Crear `shell` por HTTP, adjuntar un cliente WS, escribir `echo HOLA` (con `--allow-input`) y ver el eco.
9. Cerrar por HTTP y comprobar que el WS recibe el cierre y que `session.list` ya no la lista como viva.
10. Cerrar una sesión delegada con `--panel-token` y sin él (200/403).

`tests/home_ui.rs` (mismo target, +2) con navegador:
11. Crear una pestaña desde el menú, cambiar entre dos pestañas y cerrar una: el socket anterior se cierra (sin huérfanos) y la activa se adjunta.
12. Sin `--allow-start`, `nueva sesión` y `cerrar` aparecen deshabilitados; sin `--allow-input`, el terminal es de sólo lectura.

Regresiones: `/terminal`, `/workspace` y `/projects` siguen en verde (sus tests no cambian).

Targets: **158 hoy → 159** (el target nuevo es `home_ops`; el resto se suma a `serve.rs` y `home_ui`).

## Verificación (Windows, PTY real)

1. `cargo test -p harpe-tui --test home_ops --test serve --test home_ui` y `target/verify-all.ps1` en 159.
2. `harpe serve --token t --allow-start --allow-input`; en `/home`, `nueva sesión → shell`: aparece una pestaña y el prompt; escribir y ver el eco.
3. Abrir un bot desde la lista: crea sesión y pestaña; `cerrar sesión` la termina y la pestaña queda `cerrada`.
4. Tres pestañas: cambiar entre ellas no deja sockets huérfanos (`harpe server stats <id>` con `subscribers` 0 en las ocultas); la cuarta avisa `3 pestañas`.
5. Sin `--allow-start`: `nueva sesión` y `cerrar` deshabilitados y 403 si se fuerza por HTTP.
6. Delegado: cerrar sin `--panel-token` → 403; con token → 200.
7. Recargar: pestañas y activa se restauran y se reconectan por snapshot; una sesión muerta aparece `cerrada`.
8. 390 px: pestañas y menú usables; nada de scroll horizontal.

## Consecuencias

- La home pasa de mirar a operar: crear, cambiar y cerrar sesiones sin salir ni usar la CLI.
- El costo es una capacidad más (crear/cerrar procesos) detrás de un flag que ya existía; se documenta la ampliación de `--allow-start` en vez de esconderla.
- Una conexión por vez mantiene el tope 8/2 intacto y evita sockets huérfanos; el precio es que una pestaña oculta no recibe output en vivo hasta que se activa.
- No hay stop de bot porque el daemon no lo sabe; inventar un registro en memoria habría dado una función que miente tras un reinicio.
- Queda fuera, explícito: capas en la home, comandos libres, adjuntar sesiones de otro daemon y persistir terminales vivas.
