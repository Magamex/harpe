# 0177 — Home unificada

Fecha: 2026-12-08
Estado: propuesta (diseño; sin implementar)

## Contexto

Las fases 0.3 a 0.12 dejaron seis páginas que funcionan y no se hablan entre sí: `/` (estado read-only), `/terminal` (una sesión), `/workspace` (capas flotantes), `/projects` (árbol y visor), `/config` (edición) y `/browser` (evidencia). Para trabajar hay que saltar entre ellas y recordar en cuál está cada cosa.

El dueño pide **una home que se sienta un cockpit**: en una sola página, árbol de proyectos, terminal viva y bots. Sin endpoints nuevos si los existentes alcanzan, sin escritura de archivos, sin tocar `/config` ni los esquemas, y sin cambios en el daemon ni en el protocolo.

## Decisión

### 1. Ruta nueva `/home`; `/` no se reescribe

`/home` es una página nueva con su HTML/CSS/JS embebidos. `/` sigue siendo la landing read-only y el destino del 302 de autenticación: cambiarlo obligaría a tocar los tests de auth y la CSP de una página que hoy no necesita `unsafe-inline`. `/` gana un enlace visible `abrir cockpit` y `/home` enlaza de vuelta a `/`, `/config`, `/projects` y `/browser` para lo que no se duplica.

Alternativa rechazada: convertir `/` en una SPA con rutas de cliente. Duplicaría el ruteo del servidor, cambiaría la CSP de la landing, rompería los tests que hoy afirman su HTML y dejaría sin página de estado a quien no usa el cockpit.

### 2. Forma: tres columnas, pestañas en móvil

- **Izquierda**: árbol de proyectos (colapsable) y, debajo, la lista de sesiones vivas con estado, flujo y `needs_decision`; los bots declarados con su rol y un botón `iniciar` (sujeto a `--allow-start`).
- **Centro**: la terminal de la sesión activa, con `terminal-core.js` (xterm 5.5 + fit) y **una sola** conexión WS a la vez.
- **Derecha** (colapsable): evidencia del último check, diff resumido y pendientes de la sesión activa, todo de sólo lectura; para editar bots o configuración, un enlace a `/config`. No se embebe el formulario de bots: sería duplicar 18 KB de `config.js` y su validación.
- **Móvil (≤720 px)**: tres pestañas —`proyectos`, `terminal`, `evidencia`—; sin drag ni columnas.

### 3. Qué se reusa y qué es nuevo

Reusado tal cual: `/ws/terminal` (un `HarpeTerminal` de `terminal-core.js`), `/api/state`, `/api/projects`, `/api/files`, `/api/file`, `/api/browser`, `/api/bots` y `POST /api/bots/<id>/start`. Ningún endpoint nuevo.

Nuevo: `serve/home.rs` (ruta, CSP, capacidades) y `assets/home.{html,css,js}`. La home no reimplementa el cliente WS ni el visor: pide las APIs y pinta.

### 4. Capacidades visibles sin inventar flags

Los controles tienen que aparecer deshabilitados cuando falta el flag, y hoy la página no puede saberlo. Se agrega a `/api/state` un objeto **aditivo**:

```json
"capabilities": { "input": true, "resize": false, "start": false, "write": true }
```

Son booleanos de `ServeOptions`, no secretos; `/api/state` ya viaja autenticado. El servidor sigue siendo la autoridad: la página sólo deshabilita, no autoriza.

### 5. Selección de sesión y persistencia

- `?session=<id>` manda al cargar (y no se pisa con lo guardado).
- Sin query: `localStorage["harpe.home.v1"]` = `{schema, session, project, right, tab}`.
- Sin nada guardado: la primera sesión viva de `/api/state`; si no hay ninguna, estado vacío `sin sesiones` con un enlace a `/terminal`.
- Cambiar de sesión **recrea** el `HarpeTerminal` (cierra el WS anterior y abre otro): una conexión por vez. Una sesión muerta al cargar cae a la primera viva con un aviso.
- El proyecto seleccionado del árbol se guarda igual, para que el visor de archivos abra donde estaba.

### 6. Permisos

Lectura siempre. Input sólo con `--allow-input`; resize sólo con `--allow-resize`; `iniciar bot` sólo con `--allow-start`. La home **no** escribe archivos ni necesita `--allow-write`. Ningún flag nuevo.

### 7. Límites honestos

- Una terminal por página: sin capas flotantes (siguen en `/workspace`); abrir dos pestañas de `/home` son dos WS y entran en el tope 8/2 vigente.
- El visor de archivos usa `/api/file` con su tope de 256 KiB; no hay streaming de archivos grandes.
- Sin cambios en el daemon, el protocolo, `/config`, los esquemas ni el layout del mux.
- La composición (qué va dónde, sesión activa) es JS: se verifica con navegador real, no con un test de Rust. Lo que sí es Rust es `capabilities` y la elección de sesión inicial, que se calcula en el server para el arranque.

## Alcance explícito

- Una sola página nueva; no se reescribe `/`, `/terminal`, `/workspace`, `/projects`, `/config` ni `/browser`.
- No hay edición de configuración en la home: sólo enlaces.
- No hay capas flotantes ni multi-terminal en la home.
- No hay escritura de archivos, ni `--allow-write`, ni endpoints nuevos.
- Sin dependencias nuevas, sin npm, sin CDN.

## Tests

Unitarios (`serve/home.rs`, target lib de `harpe-tui`):
1. `capabilities(options)` refleja los cuatro flags y no incluye nada más.
2. `initial_session(requested, sessions)`: query viva gana; query muerta o desconocida cae a la primera viva y marca `requested_missing`; sin sesiones devuelve `None`.
3. El JSON de arranque de `/home` sólo lleva `{session, capabilities}`: sin tokens, sin rutas.

HTTP (`tests/serve.rs`, mismos targets):
4. `/home` sin token → 401; con token → 200 y `text/html`.
5. CSP de `/home` estricta (`script-src 'self'`, sin `unsafe-inline`), y la página referencia `/terminal-core.js`, `/vendor/xterm.js`, `/vendor/xterm.css` y `/vendor/addon-fit.js`.
6. Los enlaces a `/projects`, `/config` y `/browser` están en el HTML.

UI real (`tests/home_ui.rs`, **target nuevo, 158**): con Edge y `serve` como hijo:
7. La página carga sin errores de consola; el árbol y la lista de sesiones están presentes; sin daemon se ve `sin sesiones` y el centro muestra el estado vacío.
8. Con `--allow-input` ausente, el contenedor de la terminal está en modo lectura (banner y `textarea` deshabilitado) y `iniciar` de bots deshabilitado; con los flags, habilitados.
9. Con un daemon y una sesión `cmd.exe /k`, el xterm se adjunta y muestra el prompt (mismo harness que `serve_ws.rs`).

Targets: **157 hoy → 158** (el target nuevo es `home_ui`; los unitarios van al lib y los HTTP a `serve.rs`).

## Verificación (Windows, PTY real)

1. `cargo test -p harpe-tui --test home_ui --test serve` y `target/verify-all.ps1` en 158.
2. `harpe serve --token t --allow-input`; abrir `/home?t=t`: árbol, sesiones y terminal; escribir en la sesión y ver el eco.
3. Sin `--allow-input`: banner de sólo lectura y textarea deshabilitado; sin `--allow-start`, `iniciar` deshabilitado y el POST responde 403 si se fuerza.
4. Cambiar de sesión en la lista: el WS anterior se cierra y el nuevo se adjunta; `localStorage` guarda la elección y recargar la respeta.
5. Sesión cerrada mientras está activa: aviso y caída a la primera viva.
6. 1280×800, 1920×1080 y 390×844: tres columnas, luego pestañas; sin scroll horizontal.
7. `/` sigue respondiendo igual y su enlace abre `/home`.

## Consecuencias

- Un solo lugar para mirar proyectos, sesiones y la terminal; el resto de las páginas queda para lo que hace mejor (configurar, capas, evidencia detallada).
- `capabilities` en `/api/state` es aditivo y sirve a cualquier página futura que necesite deshabilitar controles.
- No se duplica el cliente WS ni el visor de archivos: la home es composición, no una segunda implementación.
- El costo es una página más que mantener y una fuente de verdad nueva para la selección (`localStorage`), acotada a `harpe.home.v1`.
- Queda fuera, explícito: capas en la home, edición de config embebida y multi-terminal. Si el dueño las quiere, son piezas con su propio contrato.
