# Changelog

Todos los cambios notables de Harpe se documentan en este archivo.

El formato sigue [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/) y
el proyecto usa [Versionado Semántico](https://semver.org/lang/es/).

## [0.43.0] - 2026-12-16

### Añadido

- **Enlace a los detalles de cada check en el modal de PR.** El nombre de cada
  check es un enlace (`target="_blank" rel="noopener noreferrer"`, color accent)
  cuando su URL empieza con `https://github.com/`; si no, queda texto plano. El
  prefijo `<estado> · ` sigue siendo texto y el modal no interpreta HTML.
- **`url` aditivo en `checks.items`.** `GET /api/github/pull`
  (`harpe-github-pull/v1`) suma `url` (string o `null`) por cada uno de los hasta
  20 checks de `items`, leída de `detailsUrl` (CheckRun) o de `targetUrl`
  (StatusContext, como fallback si falta `detailsUrl`). Se acepta sólo
  `https://github.com/` de hasta 512 bytes y sin controles, con el mismo
  `github_url` del resto; una URL `http`, de otro host, larga, con controles o
  ausente queda `null`. `name`, `state`, los conteos, `truncated` y `checks: null`
  en error no cambian.

### Corregido

- **Flake de foco en `home_ui` (sólo test).**
  `home_search_esc_clears_and_the_terminal_keeps_the_slash` espera
  `--wait-text "conectado"` tras los `--wait-selector` y antes de
  `--click "#tree"`, como su segundo bloque: el `onopen` del WebSocket del
  terminal hace `term.focus()` y podía robarle el foco a `#search-input` si la
  conexión abría tarde en Windows CI. Conserva `/`, `Escape`,
  `#search-input:focus` y `#search-results[hidden]`; no cambia el producto.

### Notas

- `PULL_FIELDS`, `gh pr view`, la caché de 30 s, el presupuesto de 3 s y los
  comentarios no cambian: `detailsUrl`/`targetUrl` ya venían dentro de
  `statusCheckRollup`, así que no hay proceso, query ni campo nuevo de `gh`.
- Sin `workflowName` ni fechas de los checks y sin logs dentro de Harpe: el
  enlace abre GitHub en otra pestaña. Las URLs externas quedan sin enlace.
- `github_url` no rechaza espacios interiores (igual que en el resto del repo):
  una URL que empieza con `https://github.com/`, mide ≤512 y no tiene controles
  pasa el filtro.
- No cambian `serve/mod.rs`, `main.rs`, `browser/`, `home.html`, `Cargo.*`,
  `PROTOCOL` ni el daemon; sin `#[test]` nuevos y sin cambios en los conteos
  (`lib` 453, `serve` 81, `home_ui` 60, `browser` 13, `layout_store` 7,
  `verify-all` 160; `node scripts/avisos-queue.mjs` sigue en 54 casos).
- Borde anotado: si un nodo trajera `"detailsUrl": null` y un `targetUrl` válido,
  `.or_else` no cae a `targetUrl` porque la clave existe; hoy `gh` omite
  `detailsUrl` en StatusContext y lo trae en CheckRun.

## [0.42.0] - 2026-12-16

### Añadido

- **Avisos de escritorio de issues.** Con `avisos` encendido, un issue reciente
  que aparece, se cierra o se reabre avisa `proyecto · issue #n · nuevo|cerró|
  reabrió`, con el mismo cooldown de 10 s compartido entre bandeja, PR e issues
  (un solo aviso por cooldown con los textos unidos). La fuente es la ventana de
  cinco issues recientes por proyecto del batch; un proyecto nuevo siembra sin
  avisar, y los avisos de PR y de issues conviven sobre el mismo switch opt-in.
- **`issues_recent` aditivo en `/api/github`.** `harpe-github/v1` suma por
  proyecto `issues_recent`: hasta cinco issues recientes
  (`issues(first: 5, orderBy: UPDATED_AT DESC)`) con `number`, `state`
  (`OPEN`/`CLOSED`), `createdAt`, `closedAt` y `updatedAt` saneados (timestamps
  de 1 a 32 ASCII alfanuméricos o `- : + .`, si no `null`; nodos inválidos
  descartados; sin títulos). `[]` en un reporte que no es `ok` o sin el alias; un
  error bajo `issuesRecent` degrada igual que `issues` (`issues_error`,
  `issues`/`issues_recent` vacíos, `partial:true`, conserva `pull`/`pulls`).
  Misma llamada GraphQL batcheada, mismo presupuesto (4,2 s/4,0 s/500 ms/50 ms)
  y tope de ocho proyectos.
- **Detalles en las listas (D-small).** Las filas de PR en borrador dicen
  `PR #n (borrador) título`. El bloque anota `issues N de total` o
  `PRs N de total` cuando esa lista está recortada (notas independientes: con
  fallo de issues no se anota el recorte de issues, pero el de PRs sí) y
  `issues <estado>` si falló la conexión de issues. La firma de repintado incluye
  borrador, totales y `truncated`.

### Corregido

- **Piso inicial de los avisos de issues (vuelta 1).** Un proyecto que arranca
  con la ventana vacía (`issues_recent: []`, `max: null`) no tiene piso temporal:
  el primer issue nuevo o cerrado con timestamp avisa. Antes el `max` nulo no se
  trataba como “sin piso”. Con `max` fijado, un timestamp prueba el evento sólo
  si es estrictamente mayor.
- **Estados y transitorios de los avisos de issues.** Un proyecto con
  `state != "ok"`, `issues_error` o `issues_recent` que no sea array no toca el
  estado ni avisa. `gated:true` resetea la línea base y descarta lo pendiente; un
  proyecto nuevo siembra; uno ausente se olvida; con el switch apagado los
  eventos se consumen sin encolar y `clearPending` descarta lo pendiente.
- **Fixes Baja del harness de 0.41.** `HARPE_GH_BARRIER` queda sólo en el test de
  paralelismo (`github_comments_barrier_harness`), y los inválidos de `--click-at`
  corren fuera de `skip_without_browser` (probados con `HARPE_BROWSER` apuntando
  a un ejecutable inexistente).

### Notas

- Límites aceptados: la ventana trae cinco issues por `UPDATED_AT`; más de cinco
  cambios entre snapshots pueden perder eventos; la reapertura de un issue nunca
  visto no se puede probar; memoria LRU de 200 vistos; sin títulos ni fechas
  legibles en los avisos; un issue sin timestamp no dispara el aviso de ventana
  vacía.
- No cambian `serve/mod.rs`, `main.rs`, `browser/`, `home.html`, `home.css`,
  `tests/support/mod.rs`, `Cargo.*`, `PROTOCOL` ni el daemon. `verify-all` sigue
  en 160 y `home_ui` en 60; `lib` suma 3 unitarios (453) y `serve` 2 (81).
- `node scripts/avisos-queue.mjs` pasa a **54 casos**: 28 previos, 22 de issues y
  4 de la vuelta 1 (`open-sin-piso`, `closed-sin-piso`, `sin-fecha`,
  `max-fijado`).
- Preexistente del batch: con ocho proyectos reales y carga fuerte, 2 de 6
  consultas dieron 1–2 filas `deadline` por la elegibilidad de 500 ms; en reposo
  3/3 ok (1907/1643/1794 ms).
- `scrollWidth` a 390 sigue manual y `--click-at` no espera a que haya un
  elemento en el punto.

## [0.41.0] - 2026-12-15

### Añadido

- **`harpe browser check --click-at <x,y>`.** Flag repetible para hacer clic con
  puntero real en coordenadas del viewport, después de `--click-after` y antes de
  `--wait-ms`: `x,y` son dos números finitos ≥0 separados por coma (espacios
  tolerados) y un valor inválido sale con código 2 y `click-at inválido: …`. Deja
  la fila aditiva `{kind:"click-at", value:"x,y", ok}` y, si falla, el problema
  `click-at: no se pudo pulsar x,y` sin abortar el resto. `--click` y
  `--click-after` no cambian.

### Corregido

- **Fixtures de `home_ui` que se vencían solos (AC-1).**
  `home_bandeja_keeps_the_row_when_the_freeze_candidate_changed` escribía
  `OTRO.md` después de capturar el candidato y guardar su recibo: pasados los
  5 s de la caché de review, la home recalculaba otro candidato y la regla
  `evidence-missing` dejaba la bandeja sin la fila esperada (el check esperaba
  2×60 s y fallaba en Windows lento). Ahora no escribe `OTRO.md`, manda un
  candidato falso en `post_freeze` (409 `el candidato cambió: recargá y congelá
  de nuevo`) y antes del check afirma en `/api/state` que hay fila de bandeja con
  motivo `acuse`: un fixture roto falla en milisegundos. El comportamiento de
  producto (recibo viejo ⇒ evidencia stale) no cambia.
- **Clic sobre un modal que crece (AC-2).** El test de cerrar el issue espera
  `--wait-after-selector "#issue-body p.issue-body"` antes de `--click-after
  "#issue-close"`: antes calculaba el centro del botón con el modal en
  «cargando…» y, si el cuerpo se pintaba entre el cálculo y el clic, el botón se
  corría y el clic caía en el cuerpo. No se tocó `click_point` ni el CSS.
- **Paralelo determinista en el test de comentarios (AC-4).** El stub `gh` gana
  un handshake opcional con `HARPE_GH_BARRIER`: view y comments escriben su
  marcador y esperan el del otro (2500 ms; si vence, exit 97), activo sólo cuando
  la variable está presente. El test de paralelo baja los sleeps a 0 y una
  ejecución serie falla de forma determinista; el handshake queda activo en todos
  los tests de `github_comments_harness` y el unitario afirma la misma espera
  restante y un `ThreadId` distinto en PR e issue.
- **Tests de `home_ui` más estables (AC-6/AC-7).** El clic afuera de los modales
  de issue y PR se automatiza con `--click-at 4,4` a 1280×800 (cae en el overlay,
  fuera de la caja centrada), y los tests de comentarios que hacían
  `--click-after .comment` pasan a esperar con `--wait-after-selector` para no
  clicar contenido que podía caer en un enlace.

### Notas

- Slice de deuda de tests y harness: **sin cambios de producto web ni servidor**
  (`home.js`, CSS y `serve/` no cambian); sin dependencias nuevas y la única
  herramienta nueva es `--click-at`.
- El conteo queda en `lib` 450/450 (suma el unitario de `parse_click_at`),
  `serve` 79/79, `home_ui` 60/60, `browser` 13/13 (suma el test real de
  `--click-at`), `layout_store` 7/7 y `verify-all` 160/160; `fmt`, clippy
  `-D warnings` y `build --release` en 0.
- `HARPE_GH_BARRIER` es interno de tests: no se documenta en el README de usuario
  y el stub queda inerte cuando la variable no está.
- Quedan fuera, como observaciones Bajas: aislar `HARPE_GH_BARRIER` sólo al test
  de paralelismo y mover el bloque de inválidos de `--click-at` fuera de
  `skip_without_browser` para poder correrlo sin navegador.

## [0.40.0] - 2026-12-15

### Añadido

- **Comentarios en los modales de issue y PR.** `#issue-view` y `#pull-view`
  muestran los últimos 5 comentarios de conversación, en texto plano, con autor,
  cuerpo corto y marcas de `minimizado`/`recortado`, leídos bajo demanda al abrir
  el detalle.
- **Campo aditivo `comments`.** `GET /api/github/issue` y `GET /api/github/pull`
  suman `comments`; los schemas `harpe-github-issue/v1` y
  `harpe-github-pull/v1` no cambian y `issue`/`pull`/`checks` quedan intactos.
  `comments` es `null` en todo reporte con `state != "ok"`; en `ok` es
  `{state, total, truncated, items}` con `items` de hasta 5 en orden cronológico
  (`{author|null, body|null, bodyTruncated, minimized, url|null}`), `total` del
  `totalCount` de GraphQL y `truncated = total > items.len()`.
- **Una consulta GraphQL acotada, en paralelo.** `comments(last: 5)` con
  `totalCount` y nodos `author{login} body url isMinimized` vía
  `gh api graphql -f query=…`, en paralelo (`std::thread::scope`) con el
  `gh issue/pr view` existente; cada una recibe el restante del presupuesto de
  3 s y las dos comparten la caché de 30 s por `(project, number)` (una entrada
  cubre ambas llamadas; fallos incluidos). Se descartaron `gh view --json
  comments` (trae el hilo completo: 231 comentarios = 3,66 s, daba `deadline`) y
  REST (devuelve los más viejos y obliga a paginar).
- **Bloque de comentarios en la UI.** Al final del modal: encabezado
  `comentarios (<n> de <total>)`; cada comentario con el autor enlazado a GitHub
  sólo si la URL es de `github.com` (o `ghost` si falta), marcas `· minimizado`
  y `· recortado`, y el cuerpo literal o `sin texto`. Vacío:
  `sin comentarios` (issue) o `sin comentarios de conversación` (PR). Si
  `truncated`, `comentarios recortados; abrir en GitHub para ver más`. Un fallo
  de comentarios con el detalle `ok` muestra `comentarios: <palabra>` sin perder
  el issue o el PR; si el detalle falla, `comments` es `null` y no se dibuja.

### Notas

- Topes y saneado: 5 comentarios; cuerpo ≤1000 caracteres por comentario
  (`\r\n`/`\r` → `\n`, controles fuera salvo `\n` y `\t`, vacío → `null`, nunca
  truncado si quedó vacío); autor ≤40 sin controles (ausente, null o vacío →
  `null`, la UI muestra `ghost`); `isMinimized` ausente → `false`; `url` sólo
  `https://github.com/` ≤512; sin fecha. El cuerpo del issue sigue en 2000 y
  comparte `clean_body`; HTML y Markdown viajan literales (la UI usa
  `textContent`/`el()`, nunca `innerHTML`). Sólo comentarios de conversación: en
  PR es `pullRequest.comments`, sin reviews ni comentarios inline.
- Si el detalle falla (`sin issue`, `sin PR`, `deadline`, `sin permiso`, …) el
  reporte es el de antes con `comments:null`. Gate, `number` inválido, proyecto
  desconocido, `sin repo` y `sin remoto` no invocan la consulta de comentarios.
  `sin gh` en comentarios sólo se cubre por unitario: si falta `gh`, el detalle
  también falla y `comments` es `null`.
- Los fallos de comentarios se cachean 30 s, como todo fallo. El `\t` se conserva
  en el cuerpo.
- `scrollWidth` a 390 no está automatizado (el harness no evalúa JS): el Tester
  lo midió por CDP (documento 390/390, modal 356/356, comentario 356/356; cajas
  con scroll al máximo, 1234 y 1510 px de contenido).
- Sin cambios en `PROTOCOL`, en las rutas de `serve` (sólo pasa `&github::run_gh`
  a los dos handlers), en flags, en el batch de 0.33 ni en `Cargo.toml`.
- Suites: `lib` 449/449; `serve` 79/79; `home_ui` 60/60; `browser` 12/12;
  `layout_store` 7/7; `verify-all` 160/160; `fmt`, clippy `-D warnings` y
  `build --release` en 0.

## [0.39.0] - 2026-12-14

### Corregido

- **El detalle de PR ya no pisa con dos clics (0.38).** `openPull` lleva una
  secuencia (`pullSeq`) que espeja a `issueSeq`: la respuesta de un clic anterior
  que llega tarde se descarta (también en el error) y cerrar el modal invalida lo
  que estaba en vuelo.
- **La búsqueda de la home se limpia al editar (0.38).** Un listener de `input`
  incrementa `searchSeq`, oculta los resultados o el «buscando…» en el acto e
  invalida la respuesta en vuelo, sin tocar el valor del campo ni lanzar una
  búsqueda nueva (sigue haciendo falta `Enter`). `clearSearch` no cambia.
- **Tests de los modales y de los detalles (0.38).** `home_ui` suma: editar
  después de Enter oculta resultados y no deja línea atrás; el poll de 5 s no
  repinta un modal abierto de PR ni de issue; con el modal abierto `/` y `?` no
  disparan sus atajos; el issue sin cuerpo muestra `sin cuerpo` y mientras carga
  dice «cargando…». `github` suma unitarios de `sin repo` y `sin remoto` para los
  dos detalles sin invocar a `gh`, y los tests de timeout de `serve` afirman que
  el stub llegó a arrancar.

### Cambiado

- **Navegación de `harpe browser check` con reintento acotado (0.39).** Si
  `Page.navigate` vence su timeout de 10 s, se reintenta una vez (dos intentos
  como máximo) sólo si queda al menos 1 s de presupuesto; antes de reintentar se
  drenan los eventos del intento viejo al colector. Un error real (conexión
  cerrada) o un `errorText` del navegador no se reintentan.
- **Fallback de carga por `document.readyState` (0.39).** `Page.loadEventFired`
  se espera en tramos de 2 s dentro de una ventana de hasta 30 s (o lo que quede
  del deadline); si un tramo vence y `document.readyState === "complete"`, la
  página se da por cargada con una nota en `problems`. `interactive`/`loading` o
  una sonda fallida siguen esperando el evento; si la ventana se agota, el check
  falla como antes. El reintento y el fallback dejan su nota en `problems`; el
  fallback marca la carga como completa.

### Notas

- **0.38 no tiene release aparte.** La deuda de la home (0.38, item 49) y la
  navegación robusta (0.39, item 50) viajan juntas en 0.39.0; el código está en
  `d69c215` + `40e714d` (0.38) y `21b03b3` (0.39).
- La evidencia sigue en `harpe-evidence-browser/v1` sin campos nuevos; no hay
  flags, endpoints ni cambios en `PROTOCOL`, `serve`, layout/ratios o
  `Cargo.toml`.
- El fallback `complete` no se pudo reproducir con Edge real: lo cubren los
  unitarios con `FakeDriver`. El reintento real se verificó con un servidor que
  retiene el primer documento.
- Los timeouts de `setup` (hasta 5 s antes de navegar) siguen fuera del deadline
  del check: comportamiento preexistente, no se tocó.
- `issueSeq`/`pullSeq` y el `scrollWidth` a 390 siguen validados a mano (el
  harness no evalúa JS).

## [0.37.0] - 2026-12-14

### Añadido

- **Detalle de un issue bajo demanda en la home.** `GET /api/github/issue`
  (`harpe-github-issue/v1`), espejo de `/api/github/pull`: gate `--allow-github`
  primero (`gated:true`, sin invocar a `gh`), después `number` (1..=1.000.000) y
  el proyecto por id; con token válido siempre 200 y el estado en el JSON (401
  sin token y 405 con otro método los pone el router). Un `gh issue view` por
  clic, con presupuesto de 3 s (kill+reap) y caché propia de 30 s por proyecto y
  número, fallos incluidos.
- **Qué devuelve.** `issue` (null salvo `ok`) con número, título (≤120), estado
  (`OPEN`/`CLOSED`/`UNKNOWN`), motivo (`completado`, `no planificado`,
  `reabierto` o null), URL sólo `https://github.com/` (≤512), autor (≤40),
  etiquetas (≤10 de ≤50 con `labelsTruncated`) y cuerpo de texto plano (≤2000
  con `bodyTruncated`): `\r\n`/`\r` → `\n`, controles fuera salvo `\n` y `\t`,
  vacío → null. Sin fechas, comentarios, `detailsUrl`, stderr, token, rutas ni
  remoto.
- **PR disfrazado y vocabulario.** `sin issue` cubre el inexistente (desde
  `Could not resolve to an issue or pull request`) y el PR que `gh issue view`
  resuelve con exit 0, detectado por segmento de la URL
  (`/<owner>/<repo>/pull/<n>`): un repo llamado `pull` con `/issues/5` es un
  issue normal. El resto: `sin gh`, `sin sesión`, `sin repo`, `sin remoto`,
  `sin permiso`, `rate`, `deadline`, `error`, `gated`; `sin PR` sigue siendo
  sólo del detalle de PR.
- **Modal propio.** Cada fila de issue suma un botón `detalle` (`.issue-open`)
  sin reemplazar el enlace a GitHub. El modal `#issue-view` muestra estado y
  motivo, `por <autor>`, título, `etiquetas: …`, enlace sólo si la URL es de
  GitHub, cuerpo literal con `white-space: pre-wrap` (nunca `innerHTML`) o
  `sin cuerpo`, y las notas de recorte; sin `issue` muestra la palabra del
  estado. Cierra con botón, `Esc` o clic afuera, el poll no lo toca y una
  secuencia (`issueSeq`) hace ganar al último clic e invalida lo que estaba en
  vuelo al cerrar.

### Notas

- `GET /api/github/pull`, el batch de 0.33, la caché de 60 s, `serve`,
  `PROTOCOL`, layout/ratios y `Cargo.toml` no cambian.
- Los fallos se cachean 30 s igual que en el detalle de PR; un cuerpo gigante
  (JSON de `gh` de más de 1 MiB, el tope de stdout) no parsea y da `error`.
- `issueSeq` y el `scrollWidth` a 390 se validaron a mano (CDP: 390/390, modal
  356/356, cuerpo 356/356); el harness no evalúa JS. El detalle de PR no tiene
  esa guarda de secuencia (sugerencia abierta del Reviewer, refinamiento
  aparte).
- El `\t` del cuerpo se conserva como texto; el resto de los controles pasa a
  espacio.

## [0.36.0] - 2026-12-14

### Añadido

- **Esperas después de las teclas en `harpe browser check`.**
  `--wait-after-selector` y `--wait-after-text` (repetibles) esperan después de
  `--press` y antes de `--click-after`, para un resultado que sólo existe tras
  tipear. Corren en ese orden real, dejan su propia fila en la evidencia
  (`wait-after-selector`/`wait-after-text`) y un fallo se reporta. Son aditivos:
  sin los flags no agregan filas ni cambian el check. `--wait-selector` y
  `--wait-text` siguen corriendo antes de interactuar.

### Corregido

- **La búsqueda en vuelo ya no repinta sobre el proyecto o el texto equivocados.**
  `runSearch` captura la secuencia, el proyecto y el texto antes del `await` y
  sólo pinta —también en el `catch`— si siguen siendo los actuales: `Esc` y el
  cambio de proyecto invalidan por `clearSearch`, dos Enter dejan ganar al último
  y tipear sin Enter no invalida nada. Antes, una respuesta que llegaba después de
  cambiar de proyecto volvía a mostrar resultados del proyecto anterior.
- **El test del flake de búsqueda queda sincronizado.**
  `home_search_clears_when_the_project_changes` espera con
  `--wait-after-selector "#search-results .search-line"` después del Enter y
  antes del clic; los `--expect-*` quedan idénticos, así que sigue probando que se
  limpian resultados con contenido. Loop 20/20 en Windows; la confirmación final
  en Ubuntu la da el CI.

### Notas

- La respuesta tardía de `/api/search` no tiene test automatizado: se validó a
  mano con CDP reteniendo la respuesta, porque `home_ui` no puede simularla.
- Tras Enter, si se edita el texto sin Enter, el panel queda en «buscando…» hasta
  el próximo Enter o `Esc`; no aparecen resultados viejos (observación Baja del
  Tester, aceptada como refinamiento aparte).
- `/slow` como primer chequeo del proceso de `browser check` puede perder
  `Page.loadEventFired` (artefacto preexistente del harness); por eso el caso sin
  flag de los tests nuevos usa `/clean`.
- El README de `browser check` lista los flags nuevos y que cada espera deja su
  fila. `serve`, `PROTOCOL`, layout y ratios y `Cargo.toml` no cambian.

## [0.35.0] - 2026-12-14

### Añadido

- **Autoguardado del sidecar de sesiones.** Con el mux abierto,
  `mux-last.json` se mantiene solo: en el poll de estado (1 s) se compara una
  firma barata (ids, `cwd`, comando y título de las humanas vivas no delegadas,
  saneados y en orden estable), la primera observación siembra sin escribir, la
  misma firma no escribe y un cambio escribe una vez. Además se escribe al salir
  (`Prefijo+d`, `Prefijo+q`) y al cerrarse el último panel, así que el último
  estado no depende de la ventana del poll.
- **Fusión con TTL de 7 días.** El autoguardado fusiona el archivo previo con el
  set vivo por `id` (el vivo gana) y conserva las cerradas 7 días; una que el mux
  ve cerrarse arranca su TTL en la hora del cierre. Los topes de 50 entradas y
  64 KiB se aplican después de fusionar, con cero sesiones vivas no se borra el
  archivo y las delegadas quedan fuera.

### Cambiado

- **El sidecar se escribe solo.** `Prefijo+s` sigue siendo la foto explícita de
  layout, ratios y sidecar, con el mismo texto y el mismo guard. El autoguardado
  sólo toca `mux-last.json`, con guard+backup y temporal+rename, y falla en
  silencio: nunca corta el mux.

### Notas

- **El manual no fusiona.** `Prefijo+s` guarda sólo las vivas y descarta las
  cerradas, aunque el automático las conserve; es una foto, no una fusión.
- Una sesión creada y cerrada entre el último poll y la salida (~1 s) puede no
  quedar registrada; una que ya estaba viva al arrancar el mux no entra hasta un
  cambio o una salida limpia.
- Un archivo editado a mano con una delegada no se puede filtrar: el formato no
  guarda la marca. El TTL corre por `saved_at`, que se actualiza al escribir.
- `serve` sigue sin escribir; schema `harpe-mux-last/v1`, `PROTOCOL`, layout y
  ratios y flags no cambian.

## [0.34.0] - 2026-12-13

### Añadido

- **Detalle de un PR bajo demanda.** `GET /api/github/pull?project=<id>&number=<n>`
  (`harpe-github-pull/v1`), con token y detrás de `--allow-github`. Con el token,
  siempre responde 200 con el desenlace en el JSON: `project` se resuelve contra
  los proyectos del `serve` (nunca con un owner/repo del cliente) y `number` va
  de 1 a 1.000.000. Sin el flag, `gated:true` y no se invoca a `gh`.
- **Qué devuelve.** `pull` con número, título (≤120), estado, borrador,
  `mergeable`, revisión, URL (sólo `https://github.com/`) y rama (≤80), y `checks`
  con `state`, los cuatro conteos, `total`, `truncated` e `items` con hasta 20
  pares `name`/`state` (`ok`, `fail`, `pending` o `skip`; nombre ≤80). Sin
  `detailsUrl`.
- **Estado `sin PR`.** El PR que se cerró o renombró entre la lista y el clic
  devuelve `sin PR` (sale del `Could not resolve to a PullRequest` de `gh`); el
  resto del vocabulario sigue: `sin gh`, `sin sesión`, `sin repo`, `sin remoto`,
  `sin permiso`, `rate`, `deadline` y `error`.
- **Modal en la home.** Cada fila de PR suma un botón `detalle` sin reemplazar el
  enlace, que sigue abriendo GitHub en otra pestaña. El modal muestra
  «cargando…», estado, revisión, borrador, mergeable, rama, la lista de checks y
  una nota si están recortados; se cierra con el botón, `Esc` o un clic afuera, y
  el poll no lo pisa. A 390 px el texto largo envuelve y la caja scrollea.

### Notas

- Endpoint y schema nuevos; `harpe-github/v1`, el batch de 0.33, `Pull`/`PullRef`,
  los flags, el daemon y `PROTOCOL` no cambian.
- Coste: un `gh pr view` por clic (~700 ms medido), con presupuesto propio de 3 s
  (mata y reapea el proceso) y caché de 30 s por `(project, number)`. Una
  segunda consulta seguida no lanza otro proceso. El batch y sus presupuestos
  quedan igual.
- La caché guarda también los fallos 30 s: reintentar el mismo PR enseguida
  devuelve la misma palabra, incluido `sin PR`.
- Sólo `github.com`; la respuesta no lleva `detailsUrl`, ni stderr, ni token, ni
  rutas, ni remoto. No escribe en GitHub.
- Límites de texto y checks: título ≤120, rama ≤80, checks ≤20 con nombre ≤80 y
  los conteos/totales sobre todos los checks del PR, no sólo sobre los 20
  mostrados.

## [0.33.0] - 2026-12-13

### Añadido

- **PRs e issues por proyecto en la home.** `GET /api/github`
  (`harpe-github/v1`, aditivo) suma por proyecto `pulls`, `pulls_total`,
  `pulls_truncated`, `issues`, `issues_total`, `issues_truncated` y
  `issues_error`; el `pull` más reciente con sus checks y su revisión sigue
  igual. Un error de GraphQL sólo bajo `issues` degrada esa lista y marca
  `partial`, sin perder el PR.
- **Una sola llamada por refresh.** Cada proyecto entra como un `repository` con
  `list` (5 PRs, sin checks), `detail` (el PR más reciente con checks, hasta 10
  contextos) e `issues` (5), ordenados por `UPDATED_AT DESC` y con `totalCount`.
  Los títulos se recortan a 120 caracteres y sólo se guardan URLs
  `https://github.com/...` de hasta 512.
- **Bloque «PRs e issues».** En la columna derecha (pestaña evidencia): PRs
  primero y después issues del proyecto activo —o del único proyecto si no hay
  activo, o de todos si hay varios—, con `PR #12 título` / `issue #40 título` y
  enlace real (`target="_blank" rel="noopener noreferrer"`) sólo si la URL es de
  GitHub; si no, texto sin enlace. Estado vacío (`sin PRs ni issues abiertos`) y
  aviso de las listas de issues degradadas. Se repinta con `r` y al cambiar de
  proyecto, no en el poll de 5 s; a 390 px se oculta con bandeja y tareas y sigue
  visible en evidencia.

### Cambiado

- **Presupuesto de `/api/github`.** Sube a 4,2 s de total y 4,0 s para `gh`, con
  la elegibilidad de 500 ms y la reserva de 50 ms; el tope sigue en ocho
  proyectos y la caché en 60 s. El detalle del PR pide hasta 10 contextos de
  checks y `truncated` avisa si hay más.

### Notas

- Aditivo: `harpe-github/v1` no cambia de nombre y `pull` conserva su forma; un
  cliente viejo ignora las listas nuevas.
- Sin endpoint, flags ni escrituras nuevas: sigue detrás de `--allow-github` y,
  sin el flag, la home muestra `github: off` y no invoca a `gh`.
- **Límite de 8+ proyectos.** Con ocho proyectos cargados el batch se midió en
  `2,87 s (7 ok, 1 deadline)`, `3,22 s (8 ok)` y `3,23 s (7 ok, 1 deadline)`. Los
  `deadline` no fueron del techo del batch: fue una fila por el sondeo de remoto
  de 300 ms por repo. El techo de 4,2 s sigue siendo el límite del proceso
  completo: si una corrida lo pasa, la fila restante queda `deadline` y el
  reporte `partial`. No se sube más el presupuesto; con menos proyectos y con la
  caché el bloque funciona.
- Se piden 5 PRs y 5 issues por proyecto y sin labels; los totales y
  `truncated` dicen cuánto queda afuera. Sólo `github.com`: una URL de otro host
  o ausente se muestra como texto, sin enlace.

## [0.32.0] - 2026-12-13

### Añadido

- **Sidecar `mux-last.json` (`harpe-mux-last/v1`).** `Prefijo+s` guarda, junto al
  layout y los ratios, el `cwd`, el comando y el título de las sesiones humanas
  vivas —el árbol primero, sin duplicados— para poder reabrirlas después de
  reiniciar el daemon. Saltea delegadas, cerradas y sin comando. Topes: 50
  entradas, 64 KB de archivo, 16 argumentos de 200 bytes, título de 120
  caracteres y `cwd` de 1024; lo que no entra se omite y el aviso cuenta `N sin
  guardar`. Escribe con guard+backup y temporal+rename; si el sidecar falla, el
  layout ya guardado se conserva y el aviso dice `reabrir no`.
- **Reabrir desde el mux.** `Prefijo+o` (o `reabrir sesión` en la paleta) lista lo
  guardado y abre la fila enfocada en un **tab nuevo**. Una entrada cuyo `cwd` ya
  no existe se ve deshabilitada (`cwd no existe`) y no se confirma.
- **Reabrir desde la home.** Bloque `reabrir`: `GET /api/reopen` lista las
  entradas (sólo lectura, con token) y el botón hace `POST /api/sessions` con
  `{kind:"reopen", entry:"<id>"}`. Requiere `--allow-start`; el cuerpo es cerrado
  (`command`, `cwd` o `path` → 400) y el servidor valida el `cwd` canónico dentro
  de un proyecto creable (`--project`/`--dir`). La sesión es nueva: id nuevo,
  `Unknown`, sin scrollback y sin decisión pendiente; hereda sólo comando, `cwd`
  y título.

### Cambiado

- **`cwd` normal en Windows.** El sidecar guarda y pasa el `cwd` sin el prefijo
  verbatim (`\\?\`), que hacía que el hijo arrancara en `C:\Windows`. En Unix no
  cambia nada y los sidecars viejos con `\\?\` se normalizan al cargar.

### Notas

- `--restore-layout` sigue siendo opt-in y no reabre sesiones: restaura layout y
  ratios y omite las sesiones muertas. El sidecar es aparte.
- El sidecar sólo se actualiza al guardar con `Prefijo+s`, no en cada cambio:
  entre dos guardados, una sesión nueva no aparece en la lista, y una entrada se
  puede reabrir más de una vez (la lista no se consume).
- Delegadas fuera: no se capturan ni se pueden reabrir. Tampoco se guardan
  tokens, notas ni contenido de pantalla.
- El comando guardado es el `argv` con el que se creó la sesión, tal como lo
  mandó el usuario; no hay expansión de shell ni de variables.
- Un `cwd` que ya no existe al guardar no se escribe (cuenta en `N sin guardar`);
  si se borra después, la entrada queda deshabilitada y no se reabre.
- No cambian `mux-layout/v1`, `mux-ratios/v1`, `PROTOCOL` (sigue 1), el daemon ni
  los flags de `serve`; `serve` sólo lee el sidecar y no escribe el perfil.

## [0.31.0] - 2026-12-12

### Añadido

- **Estado declarado por el agente (`OSC 7501`).** Un programa puede decir en qué
  estado está por salida estándar: `ESC ] 7501 ; state=… ST`, con `idle`,
  `working`, `done`, `blocked`, `error` y `state=clear`. Las claves van en pares
  `clave=valor` separados por `:` (también se acepta `;`), y `msg`/`title` en
  base64 UTF-8 para que `;`, `=` o acentos no rompan el parser. Sirve para
  agentes sin plugin: el detector deja de adivinar por pantalla mientras haya
  declaración. El cuerpo se topa a 4096 bytes y el texto a 120 caracteres.
- **Detección de soporte.** `OSC 7501;?` pregunta si el terminal entiende el
  protocolo; `harpe` responde en el PTY con la lista fija de estados y kinds, una
  sola vez y aunque la consulta venga partida entre chunks. Si el agente no
  pregunta ni declara, todo sigue por heurística, como antes.
- **`Blocked`, un estado propio.** Una declaración `blocked` no se convierte en
  `WaitingPermission`: la bandeja la muestra como motivo `bloqueo` (orden
  `permiso > bloqueo > error`), `harpe agents` le da su icono y su detalle, y el
  workflow la trata como «necesita decisión» con la regla y el gate `blocked`,
  que arranca encendido y se suma sin romper configuraciones viejas. No concede
  ni quita permisos.
- **`declared` en `SessionInfo`, aditivo.** El campo lleva estado, `kind`, `msg`
  y `at`, con `serde(default)`; `PROTOCOL` sigue en 1 y un lector viejo lo
  ignora.
- **Web.** La fila de sesión marca `declarado` y deja `kind`, `msg` y la edad en
  el tooltip (`hace 45s` bajo el minuto, `hace Nm` después); a 390 px la fila
  envuelve sin scroll horizontal. El texto se limpia de controles y se recorta
  otra vez del lado del servidor.

### Cambiado

- **Precedencia explícita: `plugin > declarado > heurística`.** Un permiso del
  plugin no lo tapa una declaración (sigue visible en el detalle, pero el estado
  es el del plugin) y la declaración gana sobre la pantalla.
- **Caducidad y vuelta a la heurística.** `state=clear`, la muerte del proceso
  (`working` y `blocked` se descartan; `done` y `error` quedan) o 10 minutos sin
  reafirmar la declaración devuelven la sesión a la heurística.
- **`Prefijo + K`.** `permisos` pasa a ser sólo el permiso del plugin y suma una
  fila `bloqueo: sí/no`; una sesión `Blocked` ya no dice `permisos: sí`.

### Notas

- **Límite conocido (ConPTY).** En Windows a veces se come el `ESC` de `ESC BEL`
  y trata `ESC X` como SOS; por eso los reportes malformados se juzgan a nivel de
  bytes (descartan sin declarar y no llegan a pantalla) y los tests de PTY real
  usan reportes bien formados.
- **La respuesta a `OSC 7501;?` no es observable con un programa PTY real** (sin
  salto de línea, consola bufferizada): la cubre
  `a_support_query_is_answered_on_the_pty`.
- Sólo el registro raíz: un reporte con `id=` se descarta, y `app` y `progress`
  se ignoran en este slice. `kind` sólo cuenta junto a `blocked`; uno desconocido
  se muestra como `other`. `idle` y `done` se ven como `Done`.
- Tests: `declared_osc_edges` (bordes `ESC BEL` y `ESC X`+BEL) sube el target a
  **160**. El PTY real cubre el reporte entero y partido, con el corte afirmado.
  La suite de GitHub corre en serie y `path_without_gh` usa el `git` real cuando
  está: estabilización de suite, no feature.

## [0.30.0] - 2026-12-11

### Añadido

- **Avisos de cambios en el PR del proyecto.** Con el switch `avisos` encendido,
  la home avisa cuando cambia el PR abierto de un proyecto: checks que pasan a
  fallar o vuelven a `ok`, revisión que pasa a cambios pedidos o aprobado, y PR
  que aparece o se cierra. El aviso dice
  `<proyecto> · PR #n · <checks> · <review>` (o `<proyecto> · sin PR`) y cubre
  hasta ocho proyectos. Reusa el switch opt-in de 0.29: sigue apagado por
  defecto y, sin permiso del navegador, no hay aviso.
- **La firma incluye los conteos.** Un cambio de 3 a 5 checks `ok` avisa aunque
  `checks.state` siga en `ok`; también entran el número de PR, el borrador y la
  revisión.

### Cambiado

- **La cola de avisos se generalizó.** `assets/avisos.js` expone `createAvisos`
  con `keyOf`/`textOf`/`edgeOf`, `setTitle` opcional y un `prime` que siembra sin
  avisar; la bandeja y los PR usan dos instancias y comparten el cooldown de
  10 s, así que dos cambios juntos dan **un** aviso con los textos unidos.
- **La bandeja vuelve a combinar motivos.** Un flush con dos motivos suena una
  vez, como `bandeja · permiso, acuse`.
- **El botón `avisos` pasó a la cabecera** de la home; a 390 px entra sin
  solapes y el contador del título no cambia.

### Corregido

- **Los estados transitorios no avisan ni pisan la firma.** `deadline`, `rate`,
  `sin gh`, `sin sesión`, `sin permiso`, `error`, `sin repo` y `sin remoto` no
  entran en la cola y conservan la última firma conocida; la vuelta a `ok` con la
  misma firma no re-avisa.
- **La primera lectura siembra sin avisar**, igual que el primer estado no
  transitorio de un proyecto nuevo; con el gate apagado, la primera respuesta al
  encenderlo vuelve a sembrar.

### Notas

- No hay endpoints, flags ni esquemas nuevos: `harpe-github/v1` y
  `harpe.home.v1` quedan igual.
- Límites del aviso: latencia de hasta ~75 s por la caché de 60 s y el poll de
  GitHub cada 15 s (`r` lo ve al instante), y el texto se recorta a 120
  caracteres, así que con varios proyectos o nombres largos puede dejar líneas
  afuera.
- El harness `scripts/avisos-queue.mjs` pasa de 5 a **28 casos** y sigue
  corriendo en `scripts/check.ps1` y en CI.
- Sólo `github.com` y sólo lectura: no se avisa de checks individuales ni de
  comentarios.

## [0.29.0] - 2026-12-11

### Añadido

- **La cola de avisos de la home es un módulo servido.** Vive en
  `assets/avisos.js` y se sirve como `/avisos.js`; la página le inyecta el reloj,
  la notificación y el título, y conserva el DOM, el permiso y el switch. Se
  extrajo sin cambiar lo visible (salvo el vaciado del toggle, abajo) y ahora se
  puede probar sin navegador.
- **Harness de Node para la cola.** `scripts/avisos-queue.mjs` corre cinco casos
  contra el mismo archivo que sirve la página, sin permisos ni CDP: dos bloqueos
  dentro del cooldown, switch apagado antes del flush, apagado y re-encendido,
  fila acusada antes del flush y fila que sale y vuelve. Lo corre
  `scripts/check.ps1` (necesita `node` en el PATH) y el job de tests de CI.

### Corregido

- **Apagar los avisos descarta lo encolado.** El toggle vacía la cola en el acto;
  antes, apagar y volver a encender sin un poll en el medio podía sonar con lo
  pendiente.
- **`PR #n · sin checks · revisión`.** Un PR sin rollup deja de verse como
  `checks sin checks`; el texto queda `PR #n · sin checks · sin revisión`.
- **Margen del presupuesto de `/api/github`.** La elegibilidad (`git config` por
  proyecto) tiene su propio sub-presupuesto de 500 ms y se reservan 50 ms para
  cerrar el reporte; el total sigue en 2,5 s, `gh` en 2 s y el tope en ocho
  proyectos. Con ocho proyectos lentos el reporte sale `deadline`/`partial`
  dentro del presupuesto en vez de comérselo.
- **`.gitignore` ignora sólo lo generado de `.harpe/`.** Recibos, revisiones,
  delegaciones, layout y evidencia quedan fuera de git; la configuración del
  proyecto queda versionable.
- **Test del camino de navegación fallida.** El caso de `harpe browser` que no
  carga usa `--wait-selector` y deja en la evidencia por qué falló, en vez de
  quedarse sólo con el timeout.
- **Guard de mojibake en `avisos.js`.** El test de assets cubre el módulo nuevo
  (y su punto medio), además de `home.css`, `home.js` y `home.html`.

### Notas

- Es deuda y pulido post-0.28: no hay endpoints, flags ni esquemas nuevos.
  `harpe-github/v1` no cambia; sólo cambia el texto de `sin checks`.
- `scripts/check.ps1` necesita `node` para el harness; en CI ya corre en los tres
  runners.
- Límite conocido: con ocho proyectos y `git` muy lento el primer request de
  `/api/github` puede pagar el escaneo del ejecutable del wrapper (2,99 s
  medidos).
- El `*.jsonl` global del `.gitignore` sigue ignorando `.jsonl` dentro de
  `.harpe/memory/` y `.harpe/tasks/`.

## [0.28.0] - 2026-12-11

### Añadido

- **PR y checks de GitHub en la home.** `GET /api/github`
  (`harpe-github/v1`) devuelve el PR abierto más reciente y sus checks por
  proyecto. Usa una sola llamada `gh api graphql` batcheada para hasta ocho
  proyectos y sólo lee.
- **Gate `--allow-github`.** Está apagado por defecto; sin el flag la home
  muestra `github: off` y no invoca a `gh`. Con el flag, el árbol y la cabecera
  muestran `PR #n · checks · revisión`, `sin PR` o `(borrador)`.
- **Caché y presupuesto.** La respuesta se cachea 60 s y `?refresh=1` la fuerza;
  el presupuesto es 2,5 s, con 2 s para `gh` y 300 ms para resolver el remoto.
  Los fallos viajan como estados (`sin gh`, `sin sesión`, `sin repo`, `sin
  remoto`, `sin permiso`, `rate`, `deadline`, `error`); el reporte marca
  `partial`/`truncated` cuando algo no entró.

### Corregido

- La cabecera repinta la línea de GitHub al cambiar de proyecto.
- Un rate limit de nivel superior se muestra como `rate`, no como `sin dato`.
- El separador de la cabecera no aparece antes del primer dato.

### Notas

- Es la primera salida a internet desde `serve`; sólo ocurre con
  `--allow-github`. No hay tokens propios: usa la sesión de `gh`.
- Sin escritura, sin comentarios y sin merge. La respuesta no lleva URL del
  remoto, rutas ni `stderr`; sólo `github.com`.
- Sin `gh` o sin sesión la fila lo dice. Con un PR sin rollup muestra `checks
  sin checks`; los checks se topan a 20 contextos.
- La caché de 60 s puede mostrar un PR o un check reciente con retraso; el
  presupuesto puede dejar proyectos parciales.

## [0.27.0] - 2026-12-10

### Añadido

- **Contador de la bandeja en el título.** La home pasa a `(N) harpe · home`
  cuando hay pendientes y vuelve a `harpe · home` al vaciarse; `N` sale del poll
  exitoso, no de un contador local.
- **Avisos de escritorio opt-in.** El botón `avisos` pide permiso y guarda la
  preferencia en `harpe.home.v1` (apagada por defecto). Anuncia las filas nuevas
  de la bandeja, como `permiso` o `acuse`, con borde `age_ms === null`, un `Set`
  de vistas, una cola para las bloqueadas y un cooldown de 10 s.
- **`browser check --expect-title`.** Compara el `document.title` exacto y lo
  deja en la evidencia; sirve para probar el contador sin un selector.

### Corregido

- La cola de avisos ya no pierde los avisos bloqueados por el cooldown: se
  guardan por fila y se anuncian cuando el cooldown lo permite.
- Al descargar la cola se revalida contra la bandeja: apagar el toggle gana y
  una fila ya acusada no suena.
- El `Set` de filas vistas se poda cuando la fila sale de la bandeja, así una
  misma sesión puede volver a avisar.

### Notas

- Sin endpoints nuevos ni escritura: los avisos son del navegador y la
  preferencia vive en `harpe.home.v1`.
- Con el daemon caído no hay avisos y el título conserva el último número.
- Reiniciar `serve` re-avisa una vez las filas presentes.
- Un permiso denegado deja `avisos: sin permiso`; en headless no se puede
  conceder permiso.

## [0.26.0] - 2026-12-10

### Añadido

- **Búsqueda en el cockpit (0190).** `GET /api/search?project=<id>&q=<texto>`
  busca por **nombre y por contenido** en el proyecto activo, agrupa por
  archivo y devuelve la línea real. ASCII-insensible, sin regex del usuario y
  sólo con rutas relativas. En la home: caja de búsqueda, resultados `ruta:línea`
  y un clic abre el visor **en esa línea**, resaltada.
- **`/` como atajo**: enfoca la búsqueda cuando el foco no está en el terminal;
  dentro del terminal `/` va al PTY. `Enter` busca y `Esc` limpia. La tabla de
  ayuda pasa a 11 filas.
- **Topes y presupuesto propios**: 2.000 archivos, 16 MB, 200 líneas, 50
  archivos, deadline 1,5 s, con `scanned`, `truncated` y `deadline` explícitos;
  caché de 5 s por `(proyecto, consulta)` con mutex aparte, fuera del poll.
- **Exclusiones del visor**: `.git` y alias, `.harpe`, `target`,
  `node_modules`, binarios, >256 KiB y symlinks/junctions.

### Corregido

- `q` se recorta **antes** de validar: dos espacios o un carácter ya no se
  cuelan como búsqueda válida ni contaminan la caché.
- Cambiar de proyecto limpia resultados y actualiza el ámbito (`buscar en …`).
- Sin coincidencias también se avisa el recorte o el deadline.
- `browser check` deja el runner limpio: mata el árbol de Edge al terminar y no
  acumula renderers entre checks.

### Notas

- Medido en este repo (572 archivos, 4,8 MB): 120 ms en frío y 36 ms tibio.
- No lee `.gitignore`: la lista de exclusiones es fija y el tope lo dice.
- La línea puede haberse corrido si el archivo cambió entre buscar y hacer clic.
- Sin búsqueda entre proyectos ni escritura.

## [0.25.0] - 2026-12-10

### Añadido

- **Poll barato de recibos (0189).** El store gana dos lecturas de sólo lectura,
  `newest()` y `for_candidate()`: agrupan por el día del id y ordenan por mtime
  dentro del día, así el poll no recorre todos los recibos en cada vuelta. El
  visor de la home (0188) y el flujo usan la misma regla de «más nuevo», así no
  pueden discrepar.
- **Un recibo roto ya no oculta el veredicto**: se omite y se prueba el
  siguiente; antes un solo archivo inválido hacía fallar `list()` y el flujo
  perdía el veredicto.
- **`for_candidate` acotado**: filtra por los 12 hex del candidato en el nombre,
  ordena por mtime y parsea hasta encontrar uno cuyo `candidate` completo
  coincida, con tope de 20 archivos. Un candidato que no sea 64 hex no toca el
  disco.

### Corregido

- **`browser check` mata el navegador cuando la navegación falla**: ante un
  timeout de `Page.navigate` o un `ERR_*` del arranque, mata el árbol del
  proceso (Windows `taskkill /T`, Unix por grupo), se salta esperas y evalúa las
  expectativas en fallo rápido. Era la causa de los `msedge` trabados que
  rompían el CI de Windows; el perfil temporal se limpia recién tras el `wait`.
- **Test de la bandeja**: la edad acepta `sin edad` o `hace N`, porque la fila
  pasa de una forma a otra cuando corre el poll.

### Notas

- Sin endpoints, UI, formato de recibo ni esquema nuevos; `ReceiptStore::list()`
  y `harpe receipts list` quedan igual.
- Regla de «más nuevo» declarada: fecha del id y después mtime; un recibo de un
  día anterior no gana aunque su mtime se toque a mano.

## [0.24.0] - 2026-12-09

### Añadido

- **El recibo de checks en la home (0188).** La columna derecha gana el bloque
  `verificación`: el último recibo con su veredicto, el conteo `passed/total` y
  la edad; la fila del candidato de la sesión activa se marca `vigente` y las
  demás `de otro candidato` (sin candidato, `sin candidato`). Al pulsar una fila
  se abre el detalle por check —`ok`/`fallo`, `exit`, duración, comando,
  hallazgos y la salida en un `<pre>` con scroll— y `Esc`, el botón o el fondo lo
  cierran. `recargar` vuelve a pedir; el poll de 5 s nunca pide ni repinta la
  lista, así no borra el overlay ni pierde el foco de la fila.
- **`GET /api/receipts` (`harpe-receipts/v1`) y `GET /api/receipts/{id}`
  (`harpe-receipt/v1`), sólo lectura y bajo demanda.** El listado escanea por la
  fecha del nombre (200 archivos, el día más nuevo completo), ordena por mtime y
  devuelve 5 filas con `truncated`/`skipped`; un archivo roto se omite y se
  cuenta. Caché propia de 5 s en mutex aparte: listar no frena `/api/state`. El
  detalle va con topes por check (20 checks, 4.000 caracteres de salida, 20×200
  de hallazgos, 8×120 de comando) y la respuesta serializada no pasa de 96 KB,
  con `truncated` y el recorte dicho. Los ids son `[A-Za-z0-9_-]{1,128}` y se
  validan antes de tocar el disco: `../`, barras o vacío son 404. Sin token 401
  y `POST` 405.

### Cambiado

- El bloque de verificación está oculto en `bandeja` y en `tareas` a 390 px,
  como el resto de los bloques de la columna derecha; la pestaña `evidencia` lo
  muestra.
- `harpe browser check` suma `--expect-visible` y `--expect-hidden`: el
  verificador distingue un bloque que existe de uno que la página esconde.

### Corregido

- **El flake de la CI de Windows:** una evaluación CDP lenta ya no aborta la
  espera de un check; se reintenta hasta el plazo del check y sólo entonces se
  devuelve el último error.
- El detalle del recibo se mide sobre el cuerpo serializado, no sobre los campos
  crudos: con 25 checks grandes la respuesta queda por debajo de 96 KB y lo
  recortado se avisa con `truncated`.
- Las flechas del árbol se guardan en UTF-8 (`▸`/`▾`) y un test de la lib falla
  si un asset vuelve a re-guardarse con otra codificación.

## [0.23.0] - 2026-12-09

### Añadido

- **Diff real de la sesión en la home (0187).** La columna derecha gana un
  visor: con sesión activa y cambios, `ver diff` pide el parche y lo pinta —la
  lista de archivos con `ruta · estado · +A −R` y, para el archivo elegido, las
  filas con su número de línea real y color por tipo (add/del/contexto/hunk/meta).
  `refrescar` vuelve a pedir, `cerrar` vuelve al resumen y un clic cambia de
  archivo sin otra request. El bloque quedó partido en `#diff-summary` (lo que
  pinta el poll) y `#diff-view` (el visor), así el poll de 5 s ya no borra el
  archivo abierto. A 390 px la lista y el parche scrollean dentro del bloque.
- **`GET /api/diff?session=<id>` (`harpe-diff/v1`), sólo lectura y bajo
  demanda.** Reusa `crate::diff::collect` del mux (status porcelain, `git diff
  HEAD`, previews de no seguidos y filtro de rutas operativas) y le suma topes
  para la web: 200 archivos, 2.500 filas, 192 KB de texto, 400 caracteres por
  fila y 300 por ruta, con `truncated` y una nota que dice cuántas líneas
  quedaron afuera. Caché propia de 5 s por directorio y 8 entradas, en mutex
  aparte: un `/api/diff` lento no frena `/api/state`. `session` desconocido es
  404, `POST` 405 y una sesión sin directorio devuelve 200 con
  `available:false` y su motivo.
- El servidor resuelve el directorio desde la sesión —worktree, repo, `cwd` y
  por último el proyecto atribuido—; el request nunca trae una ruta.

### Corregido

- El `collect` compartido corre con `--no-optional-locks` y
  `GIT_OPTIONAL_LOCKS=0`: leer el diff ya no refresca el índice de git.
- La nota del recorte suma lo que corta `collect` y lo que corta la web contra
  el numstat, así es exacta con cualquier tope; las rutas operativas
  (`.harpe-delegation.md`, `.harpe-annotations.md`) no cuentan como cambios
  visibles.
- El preview de un archivo no seguido recortado avisa su `truncated`, la UI
  muestra una sola línea de resto y el visor pinta su barra con motivo cuando
  `available:false`.
- El primer botón del menú de nueva sesión recibe el foco aunque la lista se
  llene después (CI de Windows): cierre por `pointerdown` y foco por
  `setTimeout`.

### Notas

- Sin flags nuevas, sin daemon, sin protocolo y sin dependencias: leer no
  requiere `--allow-*`. `/api/state` sigue en `harpe-web/v1` sin la clave del
  parche.
- Es el cambio **sin commitear** de la sesión, no un diff entre ramas o
  commits; las anotaciones siguen en el mux.

## [0.22.0] - 2026-12-09

### Añadido

- **Atajos de teclado en la home (0186).** Con el foco fuera del terminal:
  `1..5` cambian de sección, `c` abre el menú de nueva sesión (con el foco en su
  primer botón), `x` cierra la pestaña activa (con su confirmación), `b`
  alterna la columna derecha, `r` refresca con sello `actualizado` y `?` abre la
  ayuda. Los atajos reusan los botones existentes, así que heredan
  `--allow-start`, las confirmaciones y el comportamiento móvil.
- **`harpe browser check --click <selector>` y `--press <tecla>`.** Entrada real
  por CDP (ratón y teclado), repetibles, en orden cargar → esperas → clics →
  teclas → expectativas; tecla desconocida sale con exit 2. Sirve a todas las
  páginas y permite automatizar el teclado, que antes sólo se probaba a mano.
- **Ayuda de atajos** pintada desde la misma tabla Rust que despacha
  (`SHORTCUTS`), así no puede mentir.

### Corregido

- El menú de nueva sesión ya no se cierra solo cuando un clic pendiente llega
  después de la tecla (cierra por `pointerdown`) y su primer botón recibe el
  foco aunque la lista se llene después o xterm se autoenfoque.
- Con el foco en el terminal **ningún atajo dispara**: sus teclas son del PTY,
  también sin haber hecho clic. `Tab` no saca del terminal (lo consume xterm);
  la ayuda y la decisión 0186 dicen “clic fuera del terminal”.

### Notas

- Sin flags nuevas de `/home`, sin RPC ni escritura nuevas. `n` y `R` quedan
  libres porque la TUI los usa (`n` siguiente panel, `R` renombrar).

## [0.21.0] - 2026-12-09

### Añadido

- **Estado git por proyecto en la home (0185).** `GET /api/git`
  (`harpe-git/v1`) devuelve, por proyecto y en el orden del árbol, la rama, si
  hay cambios, cuántos (`1/2/u` más los no seguidos) y cuántos commits por
  delante y por detrás del upstream. Sólo lectura: `git status --porcelain=v2`
  con `--no-optional-locks` y `GIT_OPTIONAL_LOCKS=0`, sin `fetch`, `pull` ni
  `checkout`.
- **Presupuesto y caché propios.** 1200 ms en total y 800 ms por repo (el que
  no entra sale con `deadline` y la respuesta marca `partial`, sin cortar el
  JSON), caché de 5 s en un mutex separado: un repo lento no toca el poll de
  `/api/state`.
- **En el árbol y la cabecera.** `rama · limpio` o `rama · N cambios`, con
  `· ↑2 ↓1` cuando corresponde; el proyecto activo repite la línea en la
  cabecera `proyectos` y sobrevive a la recarga. Se pide al cargar y cada 15 s.
  Sin pestaña móvil nueva.

### Notas

- Sin rutas, remotos, upstream ni `stderr` en la respuesta: sólo rama, conteos
  y un error fijo (`no repo`, `sin git`, `git`, `deadline`). Tope de 8
  proyectos por respuesta con `truncated`, y de 999 cambios por fila.
- `ahead`/`behind` reflejan lo último que sabe el repo: no hay `fetch`.
- `/api/state` sigue igual (sin clave `git`); `/config`, `bots.json`, los
  esquemas, el daemon y el protocolo no cambian. Sin dependencias nuevas.

## [0.20.0] - 2026-12-09

### Añadido

- **Proyecto durable por sesión (0184).** `SessionInfo` publica `cwd` y `title`
  (aditivos, `serde(default)`), así que el servidor atribuye cada sesión a su
  proyecto por el directorio en que corre: la atribución **sobrevive a
  reiniciar `serve`**, a la CLI y a una segunda corrida sobre el mismo daemon.
  La comparación es por componentes (gana el root más específico) y al
  navegador sólo viaja el id de proyecto, nunca la ruta.
- **Nombre por sesión.** El servidor deriva `shell · <proyecto>`,
  `shell · <carpeta>` o `bot <id>`; la pestaña, la cabecera y la fila lo
  muestran en lugar de `cmd.exe` repetidos. Sin título (daemon viejo) cae al
  label de siempre.
- **Compatibilidad sin subir el protocolo.** Un daemon nuevo y un `serve` viejo
  (y al revés) siguen funcionando: `harpe compat` sigue en protocolo 1.

### Corregido

- Una sesión creada por la CLI en la raíz de un proyecto ahora se atribuye a
  ese proyecto; `sin proyecto` queda sólo cuando el directorio está fuera de
  todos los roots declarados.
- Los tests que usaban `/bin/true` (inexistente en macOS) pasan a
  `/bin/sh -c true`.

### Notas

- Sin flags nuevos; `/config`, `bots.json`, esquemas y daemon sólo cambian de
  forma aditiva.

## [0.19.0] - 2026-12-09

### Añadido

- **Tareas en la home (0183).** `/api/state` suma `tasks`: una fila por tarea
  del proyecto con id, título, tamaño, riesgo, abierta/cerrada, edad en días,
  pendientes, última línea de avance y las sesiones vinculadas (hasta cuatro).
  Tope de 50, con caché de 5 s; sólo lectura, sin rutas ni contenido crudo.
- **Sección `Tareas`.** Contadores por estado, filtro `abiertas/cerradas/todas`
  que se recuerda en `harpe.home.v1`, y quinta pestaña en móvil (≤720 px).
  Cuando la tarea tiene sesión vinculada, `ir` salta a su pestaña.
- **Vínculo real, sin heurísticas.** Se expone el vínculo que el routing ya
  calculaba (auditoría del delegado o la única tarea abierta del proyecto).
- **Vive sin daemon.** Las tareas son archivos del proyecto: se muestran aunque
  el daemon no responda, y la página lo dice en vez de vaciar la sección.

### Corregido

- Un archivo de tarea corrupto no rompe el JSON de `/api/state` ni la página.

### Notas

- Las tareas no se crean ni se mueven desde la web: no hay RPC y no se inventó;
  la CLI sigue siendo la que escribe. Estados por tarea: abierta o cerrada; el
  paso del workflow sigue siendo por sesión.

## [0.18.0] - 2026-12-08

### Añadido

- **Sesiones en el proyecto elegido (0182).** `POST /api/sessions` acepta
  `"project"` y crea la shell en la raíz de ese proyecto. El id se valida
  contra los proyectos declarados al servidor (nunca una ruta), así que la web
  no puede pedir un directorio arbitrario. Sin `project`, la shell arranca en
  el directorio donde corre `harpe serve`.
- **Menú por proyecto.** El `+` de la home ofrece `shell en <proyecto>` por
  cada proyecto creable, con el proyecto activo del árbol primero, y la
  pestaña/fila muestra `proyecto: <nombre>` o `sin proyecto`.
- **Atribución honesta.** `/api/state` suma `session.project` desde un mapa de
  la corrida y desde el `repo` de los delegados; una sesión creada por la CLI
  o en otra corrida del servidor queda sin proyecto, en vez de adivinar.

### Corregido

- El 200 de congelado devuelve `lenses` como arreglo de lentes, igual que el
  artefacto, en lugar de la cantidad.
- Los proyectos que sólo existen por una sesión delegada no se ofrecen para
  crear sesiones humanas.

### Notas

- `project` no se combina con `kind:"bot"`: el `cwd` del bot está declarado en
  `bots.json`. Sin flags nuevos; daemon, protocolo y esquemas iguales.

## [0.17.0] - 2026-12-08

### Añadido

- **Congelar desde la home (0181).** `POST /api/review/freeze` congela el
  candidato de revisión de una sesión reusando el motor de `harpe review
  freeze`, con el mismo guard y el mismo artefacto byte a byte. El cuerpo es
  cerrado (`session` y `candidate` opcional) y el servidor resuelve repo,
  `.harpe`, paths, config y los checks del proyecto.
- **`freeze_at` en el motor.** Calcula el candidato, lo compara con el que la
  persona confirmó y sólo entonces escribe: si el diff cambió en el medio, no
  hay archivo.
- **Botones `congelar` y `acusar` en la bandeja**: la fila `acuse` ofrece
  congelar mientras no hay congelado y acusar cuando lo hay, con confirmación
  (incluye el nivel cuando el routing lo trae) y avisos; `Flow.frozen` es
  aditivo en `/api/state`. El circuito completo de revisión se cierra en la
  home.
- **Idempotente**: congelar dos veces devuelve `already: true` sin reescribir.

### Corregido

- El media type de las puertas de review se compara exacto: `application/jsonx`
  y `application/json-patch+json` responden 415.
- Un `candidate` en mayúsculas se normaliza y acusa/congela el mismo candidato,
  en vez de dar un 409 falso.
- Un test de `/api/state` espera una respuesta con `diff` y `routing` juntos en
  lugar de cortar en la primera, que fallaba de forma intermitente bajo la
  suite completa.

### Notas

- `--allow-write` se documenta como escritura de configuración, congelados y
  acuses bajo `.harpe/`; sin flag nuevo. Sin cambios en `/config`,
  `bots.json`, esquemas, daemon ni protocolo.

## [0.16.0] - 2026-12-08

### Añadido

- **Acusar desde la home (0180).** `POST /api/review/ack` acusa el candidato de
  revisión de una sesión reusando el mismo motor que `harpe review ack`
  (recalcula el candidato, exige el congelado y escribe con guard, backup y
  `tmp`/`rename`). El cuerpo es cerrado (`session` y `candidate` opcional): el
  servidor resuelve repo, `.harpe` y paths, y no acepta `repo`, `paths`,
  `findings` ni `note` del cliente.
- **Botón `acusar` en la bandeja.** Junto a `copiar acuse`, con confirmación,
  deshabilitado sin `--allow-write`; al acusar, la fila desaparece en el
  siguiente poll. Un candidato que cambió responde 409 y deja la fila con el
  motivo.
- **Idempotente.** Acusar dos veces devuelve `already: true` sin volver a
  escribir; el acuse de la web es byte a byte el mismo que el de la CLI.

### Cambiado

- `--allow-write` se documenta como escritura de configuración **y acuses**
  bajo `.harpe/` (sigue sin haber flag nuevo).

### Notas

- Los hallazgos se graban en cero, igual que `ack` sin `--findings`, y el
  diálogo lo dice. Sin congelado previo, el endpoint responde 409.

## [0.15.0] - 2026-12-08

### Añadido

- **Bandeja operativa en la home (0179).** La columna derecha de `/home` ahora
  muestra lo que espera a una persona con motivo, sesión y edad, ordenado por
  prioridad (`permiso`, `error`, `acuse`, `cerrado`) y por antigüedad. La fila
  entera salta a la pestaña de esa sesión (o la agrega, hasta tres).
- **Motivo `acuse` y comando listo.** Un panel con el paso `ack-required`
  aparece como `acuse`; `copiar acuse` deja en el portapapeles
  `harpe review ack --candidate <sha> --approve` con el SHA completo, sin
  ejecutar nada.
- **Edad honesta por motivo.** La edad de una fila se reinicia cuando cambia el
  motivo (estado, decisión, regla o acuse), no cuando se recarga la página.
- **Cuarta pestaña en móvil.** A ≤720 px la barra suma `bandeja`, la misma lista
  de la columna derecha; `evidencia` y `diff` siguen en su pestaña.

### Cambiado

- `flow.candidate` se suma a `/api/state` (aditivo): el SHA-256 completo del
  candidato de revisión, sólo cuando hay revisión lista.

### Notas

- Sin endpoints nuevos, sin flags nuevos, sin escritura: acusar y mover tareas
  siguen siendo de la CLI. Con el daemon caído la bandeja queda vacía y avisa
  `daemon no responde`.

## [0.14.0] - 2026-12-08

### Añadido

- **Sesiones desde la home (0178).** `/home` suma `POST /api/sessions` con un
  cuerpo cerrado (`{"kind":"shell"}` o `{"kind":"bot","id":…}`): el servidor
  resuelve el comando y el servidor valida el resto, así que la web no puede
  inyectar argumentos. `POST /api/sessions/<id>/close` cierra una sesión (la
  delegada exige su token de panel).
- **Tres pestañas en la home.** Crear (`+`, shell o un bot), cambiar y quitar
  (`×`) hasta tres terminales, con una sola conexión viva: la anterior se cierra
  antes de abrir la siguiente. Cerrar pide confirmación y una sesión cerrada
  queda marcada, sin reintentar el WebSocket.
- **Árbol operativo.** Proyecto activo recordado junto con las pestañas y
  `copiar ruta` en el visor.

### Cambiado

- **`--allow-start`** ahora significa «iniciar y cerrar sesiones y bots»; la
  ayuda del flag y el README lo dicen. No hay flag nuevo.

### Notas

- Sin cambios en `/config`, `bots.json`, esquemas, daemon ni protocolo; las
  capas siguen en `/workspace`.

## [0.13.0] - 2026-12-08

### Añadido

- **Home unificada (0177).** Nueva página `/home` que junta lo que antes había
  que buscar en `/`, `/terminal`, `/projects` y `/config`: árbol de proyectos
  con visor de archivos, la lista de sesiones vivas con su estado, los bots con
  su botón de arranque y la terminal de la sesión activa, más una columna
  derecha colapsable con evidencia, diff y pendientes. Una sola conexión
  WebSocket por página: cambiar de sesión cierra la anterior antes de abrir la
  nueva. En pantallas de hasta 720 px, tres pestañas (proyectos, terminal,
  evidencia) sin scroll horizontal.
- **Selección de sesión recordada.** `?session=` manda al cargar; si no,
  `localStorage["harpe.home.v1"]`; si no, la primera sesión viva. Una sesión
  pedida o activa que ya no está viva avisa y cae a la primera viva.
- **`capabilities` en `/api/state`.** Campo aditivo con los cuatro permisos
  (`input`, `resize`, `start`, `write`) para que las páginas deshabiliten sus
  controles; el servidor sigue siendo la autoridad. `/` gana el enlace
  `abrir cockpit`.

### Corregido

- `?t=` en `/home` ya no descarta `?session=`: redirige conservando la sesión
  pedida cuando es un id seguro y elimina el token de la URL.
- El terminal en sólo lectura deja el textarea de xterm no enfocable
  (`readOnly`, sin tabulación), sin cambiar `/terminal` ni `/workspace`.

### Notas

- Sin escritura de archivos, sin endpoints nuevos fuera de `/home`, sin flags
  nuevos; `/config`, los esquemas, el daemon y el protocolo quedan igual.

## [0.12.0] - 2026-12-08

### Añadido

- **Crear y editar bots desde `/config` (0176).** El panel de bots suma un
  formulario guiado (`id`, `name`, `role`, `command`, `cwd`, `provider`,
  `memory`) que compone o actualiza `bots.json` en el editor existente:
  conserva los demás bots, comprueba id único y topes, y marca el editor como
  sucio sin tocar el archivo. «editar» carga un bot en el formulario y «quitar»
  lo saca del editor. El guardado sigue por el `PUT /api/config/bots` de
  siempre, con validación, guard y backup.
- **Un solo validador.** `POST /api/config/<name>/validate` (de sólo lectura,
  con token y Origin, cuerpo acotado a 64 KiB) corre el mismo
  `validate_text` del guardado. El formulario valida contra él antes de tocar
  el editor: si el documento no es válido, muestra el motivo (sin repetir
  valores) y deja el textarea intacto.
- Sin `--allow-write`, el formulario y sus botones quedan deshabilitados.

### Corregido

- El compositor del formulario de bots ya no puede insertar un documento que el
  servidor rechazaría (antes, con el formulario vacío, insertaba un bot con
  `id`/`name`/`command` vacíos).
- El rol documentado es `tester` (el schema nunca aceptó `browser-tester`).

## [0.11.0] - 2026-12-07

### Añadido

- **Proyectos, árbol y visor (0175).** `harpe serve --project <ruta>` (repetible)
  suma proyectos a la corrida (también el de `--dir` y los de sesiones vivas).
  API de sólo lectura: `GET /api/projects`, `/api/files` (árbol acotado a 500
  entradas, `.git` oculto, symlinks saltados) y `/api/file` (texto ≤256 KiB,
  binarios detectados). La página `/projects` muestra árbol y visor con números
  de línea, sin escritura.
- **Seguridad del visor:** `.git` se oculta y rechaza también por sus alias de
  Windows (`.GIT`, `.git.`, `GIT~1`), comparando el nombre normalizado y el path
  canónico contra la raíz canónica de `.git`.

## [0.10.0] - 2026-12-07

### Añadido

- **Modelos locales en `/config` (0174).** `GET /api/providers/detect` (token,
  sólo loopback, caché de 30 s, `spawn_blocking`) y un panel que lista los
  runtimes y modelos detectados. Los botones default/worker/reviewer **sólo
  editan el textarea** de `providers.json` (compositor que conserva el
  documento y marca el editor como sucio); el guardado sigue por el botón
  existente, con guard/backup/validación. Sin `--allow-write`, los botones están
  deshabilitados. Sólo lectura desde el endpoint: no escribe archivos.

## [0.9.0] - 2026-12-07

### Añadido

- **Runtimes locales en `K` (0173).** El panel de capacidades muestra hasta tres
  líneas `local: <runtime> <endpoint> · N modelos` con lo que detectó
  `providers detect` en loopback, o `local: sin runtimes`. La detección corre en
  segundo plano con caché de 30 s y `r` la refresca; `K` nunca espera la red.
  Sólo lectura: no escribe `providers.json` ni elige modelo.

## [0.8.0] - 2026-12-07

### Añadido

- **`harpe providers detect` (O2b).** Lista los runtimes de modelos locales que
  responden en loopback (Ollama en 11434, LM Studio en 1234, llama.cpp en 8080)
  y los modelos que exponen, con `--json` (`harpe-providers-detect/v1`). Sólo
  lectura: no descarga, no ejecuta prompts y no toca endpoints LAN/remotos; los
  declarados en `.harpe/providers.json` sólo se suman si son loopback. Sin
  dependencias nuevas (HTTP/1.1 mínimo sobre `TcpStream`).

## [0.7.1] - 2026-12-07

### Corregido

- **Descubrimiento de navegador en Linux.** `google-chrome` pasa antes que
  `chromium` en PATH para no elegir el snap de Ubuntu, que arranca pero no abre
  CDP. `HARPE_BROWSER` sigue teniendo prioridad.
- **Limpieza del navegador en Unix.** Chrome se lanza en su propio grupo de
  procesos y se mata el grupo completo (`kill(-pid, SIGKILL)`) además del
  padre, para que zygote/crashpad no dejen el perfil temporal ocupado.

## [0.7.0] - 2026-12-07

### Añadido

- **Instalador Windows per-user (W3a).** `harpe-v0.7.0-windows-x86_64-setup.exe`
  instala en `%LOCALAPPDATA%\Programs\Harpe` sin pedir administrador, agrega la
  carpeta al PATH del usuario y se desinstala limpio desde "Aplicaciones
  instaladas". No crea servicios, tareas programadas, accesos directos ni
  autoarranque, y no toca los `.harpe/` de los proyectos. El zip portable sigue
  disponible como alternativa. El instalador no está firmado: Windows puede
  mostrar SmartScreen.

- **`harpe update --check` (W3b).** Consulta los tags del repo público con
  `git ls-remote --tags --refs` (sin dependencias nuevas) y dice si hay una
  versión más nueva: `update`, `up_to_date`, `local_newer` o `unknown`. Sólo
  lectura: no descarga, no escribe archivos ni caché, no reemplaza el binario y
  no hay auto-update. `--json` emite `harpe-update-check/v1`; timeout propio de
  10 s, salida acotada a 1 MiB y exit 2 si no se pudo comprobar. El remote se
  cambia con `HARPE_UPDATE_REMOTE`.

## [0.6.0] — 2026-12-06

Primera versión publicada después de `v0.1.0`. Reúne las fases 0.3–0.6: shell
web, terminal, comandos guardados, capas flotantes, configuración con escritura
segura, workflow configurable, bots con rol y verificación web con evidencia.

### Añadido

- **Panel web local (`harpe serve`).** Superficie servida por el binario en
  `127.0.0.1` con token por corrida: imprime la URL, el token pasa a cookie
  `HttpOnly` mediante `302` y la página muestra sesiones, estado, paso de
  workflow y acuse (`estado · panel · flujo · siguiente · ack`) con polling.
  `/api/state` (`harpe-web/v1`) agrupa por el layout guardado sin escribirlo, usa
  el binding de RDD por panel y devuelve `200` aunque el daemon no responda. La
  0.4 sumó terminal y escritura opt-in; la 0.6, evidencia de navegador.
- **`axum` 0.8** con `default-features = false` (`http1`, `tokio`) como base del
  shell; es también la base del WebSocket al PTY (0.4) y del cliente CDP (0.5).

- **Diff resumido en el panel web.** `git status --porcelain` +
  `git diff HEAD --numstat` con `--no-optional-locks` (no refresca el índice),
  topes de 200 archivos y 5.000 no rastreados, y `available:false` sólo cuando
  git falta, no es un repo o falla. Sin parches, previews ni rutas.
- **Bandeja del servidor.** `permiso`, `error` y `cerrado` (sólo delegados) con
  `age_ms` desde la primera observación del servidor (`sin edad` la primera
  vez). Sin colas ni última línea: eso es estado del mux y no se inventa.
- **Routing en la web.** Rol, nivel, tamaño y proveedor declarado reusando la
  tabla de `e`, con `same_model`; el endpoint no se expone.
- **Caché compartida entre requests** (5 s, 16 entradas) para diff, tamaños,
  review y edades: el polling de 1,5 s no vuelve a correr git. Deadline de
  900 ms con `partial` y recorte determinista.
- **Terminal web (`/terminal`).** xterm.js 5.5.0 vendorizado (MIT, hashes
  fijados, sin CDN) y un WebSocket contra el PTY con snapshot, input, resize,
  reconexión y `detach` limpio. `--allow-input` habilita escribir;
  `--allow-resize`, cambiar el tamaño (afecta a todos los viewers).
  `--panel-token` adjunta paneles delegados y se resuelve por attach. Límites de
  4 conexiones, 2 por sesión y frames de 64 KB; CSP estricta.
- **Comandos guardados.** `.harpe/commands.json` (`harpe-commands/v1`) con
  variables `{nombre}`, validado y escrito sólo por `harpe commands
  list|show|add|remove` con guard y backup. En `/terminal` se eligen, se
  completan sus variables y se envían al PTY con confirmación; el render es del
  servidor y requiere `--allow-input`. Sin shell propio.
- **Workspace con capas flotantes.** `/workspace` suma una terminal base y hasta
  6 capas flotantes con posición, tamaño, apilado, minimizar y zoom; cada capa es
  una terminal real. La disposición vive en `localStorage`
  (`harpe-web-layout/v1`), no en archivos, y se restaura al recargar; las
  sesiones que ya no existen se omiten con aviso. El tope de WebSocket sube a 8
  conexiones (2 por sesión) y en móvil las capas se apilan como hojas. El
  cliente WS se comparte con `/terminal`.
- **Configuración web (`/config`).** Edición de `profile`, `providers`, `review`,
  `checks`, `commands`, `workflow` y `bots` con `--allow-write`: allowlist
  cerrada, validación por dominio antes del disco, secretos rechazados,
  `Origin`+token, guard, backup y escritura atómica. `/api/state` publica sólo
  metadatos y el contenido se lee por `GET /api/config/<name>`.
- **Workflow configurable.** `workflow.json` (`harpe-workflow-config/v1`) ajusta
  seis gates y las etiquetas/comandos del flujo determinista, sin estados ni
  transiciones nuevas. Sin archivo el comportamiento es idéntico; un archivo
  inválido usa el default y muestra el motivo. `ack_required:false` permite
  `listo` sin acuse y se muestra como `acuse: no exigido`.
- **Bots con rol.** `bots.json` (`harpe-bots/v1`) declara hasta 20 bots con id,
  nombre, rol, comando, `cwd` dentro del proyecto, provider y memoria. Con
  `--allow-start`, `/config` los lista y `iniciar` crea una sesión real en el
  daemon (sin shell ni worktree) que se abre en `/terminal`. `GET /api/bots`
  sólo publica metadatos.
- **Verificación web (`harpe browser`).** Checks con Edge/Chrome headless por
  CDP: navegar, esperar selector/texto, consola, red, status y screenshot
  opcional; exit 0/1/2. Evidencia JSON+PNG en `.harpe/evidence/browser/` sin
  cookies, cabeceras, cuerpos ni query; `--candidate` la marca `stale` si el
  diff cambió. Un favicon 404 no falla; otros recursos 404 sí.
- **Evidencia en el cockpit.** `/browser` lista la evidencia y abre JSON/PNG
  (sólo lectura); `e` muestra la última evidencia del panel sólo si coincide con
  su candidato. La ruta de evidencia valida nombre, extensión y symlinks. La web
  no lanza checks.

### Cambiado

- Suite de **155 targets** y **44 piezas** posteriores a `v0.1.0`; documentado en
  `docs/decisions/0164`. La fase 0.6 queda completa: motor CDP y cockpit.

## [0.2.0] — 2026-12-03

Segunda versión, todavía MVP fase 1 y sin binarios publicados. Reúne las piezas
que quedaron después de `v0.1.0`: notificaciones, fan-out, skill, diff,
comparación del fan, anotaciones, cola de mensajes, difusión al fan, multilínea,
bandeja de entrada, capacidades por panel, confianza de entrada, filtro de salida,
búsqueda entre paneles, números de línea reales, zoom de panel, copia de
`path:línea`, filtro de anotaciones, edición de mensajes en cola, paquete de
relevo, paleta de acciones, búsqueda en la salida, bandeja con edad,
redimensionar con mouse, el endurecimiento del guard, la compatibilidad de
versiones, el flujo ODD, el proveedor local declarado, el ciclo RDD, su vista por panel, el routing proporcional y el paquete Windows preparado.

### Añadido

- **Notificaciones nativas.** Aviso OSC 9 cuando un panel necesita una decisión y
  la terminal no tiene foco, con `+N` por lote, enfriamiento y `--notify` /
  `--no-notify`; sin dependencias nuevas.
- **Fan-out de 2 a 3 agentes.** `D` con varias ranuras, candidato congelado,
  worktrees hermanos `-fan1..N`, preflight antes de escribir, tab `fan-<hash8>` y
  retiro por panel; `MAX_PANELS` sube a 3 con una sola fuente.
- **Skill de Harpe.** `harpe skills builtin` publica una skill corta y sellada
  para que otro agente liste sesiones, cree, delegue y consulte el flujo;
  `install` la deja en `.opencode/skills/harpe/SKILL.md` con backup, y los límites
  3/3/2 salen del código.
- **Diff del panel.** `Prefijo+G` abre un overlay de sólo lectura con el diff del
  worktree del panel (o del cwd del mux en uno humano): git sin conversores,
  topes de 6.000 líneas/512 KB y 1.500 por archivo, no rastreados con preview,
  binarios, lista de archivos y copia de ruta.
- **Comparación del fan.** `Prefijo+C` en un tab `fan-*` toma una foto de los
  diffs de sus paneles, compara por ruta con un hash de las líneas añadidas o
  borradas y marca `difiere` / `solo en fanN`; `r` refresca y el diff de cada
  panel se abre con el mismo renderer.
- **Anotaciones sobre el diff.** `a` anota la línea actual, `e`/`x` editan o
  borran, `A` lista y `w` exporta un handoff a `.harpe/annotations/<id8>.md` con
  backup. El anclaje es por texto y ocurrencia, marca las notas perdidas como
  `stale` y no envía nada al agente.
- **Cola de mensajes por panel.** `Prefijo+i` encola mensajes de hasta 2.000
  caracteres y 40 líneas y drena uno por transición `Working → Done` de cada
  panel adjunto; `Enter` inserta línea y `F2` encola. `Enter` en la lista hace
  steer inmediato con `y/N`. El indicador `· N en cola` vive en el título y la
  cola se descarta al cerrar o morir el panel.
- **Difusión al fan.** `Prefijo+B` manda el mismo mensaje a los paneles del tab
  fan con preflight todo-o-nada: si uno no está disponible o tiene la cola
  llena, no recibe ninguno; cada cola lo envía cuando su panel queda idle.
- **Mensajes multilínea.** Los editores de la cola y la difusión comparten
  `Enter` para nueva línea y `F2` para enviar, con 2.000 caracteres/40 líneas.
  El envío usa bracketed paste sólo en paneles que lo declaran y rechaza el
  multilínea en los que no.
- **Bandeja de entrada.** `Prefijo+I` lista, desde cualquier tab, los paneles que
  esperan permiso, error, cola sin drenar o cierre delegado, con prioridad,
  `workspace/tab` y salto al panel con `Enter`.
- **Capacidades por panel.** `Prefijo+K` muestra, con la fuente de cada dato, qué
  soporta el panel: modos runtime (pegado, mouse, foco, pantalla alterna) y
  convenciones verificadas sólo donde el repo las probó. Lo desconocido es `?`,
  no una promesa.
- **Confianza de entrada.** `Prefijo+Y` cicla asistido → autónomo 15 min →
  manual por panel delegado. `Manual` exige confirmación para teclas de control
  aunque el panel esté desbloqueado; el pase permite teclas, cola y difusión sin
  preguntar y expira solo. No cambia los permisos internos del agente.
- **Filtro de salida.** `Prefijo+O` abre el scrollback filtrado (blancos,
  duplicados `[xN]` y líneas largas), con `t` para volver al texto crudo, `y`
  para copiar el modo visible y `w` para guardar la ventana cruda en
  `.harpe/logs/<id8>.log` con backup. No filtra el PTY en vivo.
- **Búsqueda entre paneles.** `Prefijo+X` busca en todos los paneles del tab,
  agrupa los resultados por panel con línea y texto, reparte el tope de 200 sin
  que un panel verboso tape a otro y `Enter` enfoca el panel y lleva su
  scrollback a la coincidencia.
- **Números de línea reales.** El diff parsea los hunks y muestra la línea real
  del archivo (nueva para `+`/contexto, vieja para `-`), y el handoff de
  anotaciones exporta esa línea, no la posición dentro del parche. Las notas
  perdidas se marcan `(perdida)` sin dibujar una fila engañosa.
- **Zoom de panel.** `Prefijo+Z` amplía el panel enfocado al cuerpo del tab y
  `Esc`/`Z` vuelven al layout. Los paneles ocultos conservan su tamaño y no
  refluyen; el zoom es transitorio y no se guarda.
- **Copiar `path:línea`.** `L` en el diff copia la ruta con la línea real y `y`
  en la lista `A` copia la anotación seleccionada; las notas perdidas copian
  sólo la ruta. No abre editores ni toca el panel.
- **Filtrar anotaciones.** `A` + `/` (o `f`) filtra por archivo, nota, tipo o
  línea; `Enter` aplica, `Esc` limpia y el segundo `Esc` cierra. `j/k`, `x` y
  `y` siguen sobre la lista filtrada.
- **Editar mensajes en cola.** `e` en la lista de `Prefijo+i` carga el mensaje
  en el editor; `F2` lo reemplaza conservando id y orden y `Esc` cancela. Un
  mensaje que ya drenó no se recrea.
- **Paquete de relevo.** `Prefijo+H` escribe `.harpe/handoffs/<id8>.md` con la
  tarea referenciada, las anotaciones con línea real, el stat del worktree y el
  handoff original, con backup y tope de 16 KB. No mueve worktree, git ni la
  conversación del agente.
- **Paleta de acciones.** `Prefijo+:` abre un buscador de las acciones del mux
  con su atajo; filtra por nombre, descripción o tecla y Enter ejecuta la misma
  acción que el atajo, con sus guardas. `j`/`k` se escriben en la consulta; la
  navegación es con flechas.
- **Buscar en la salida.** Dentro de `O`, `/` busca en la ventana cruda
  (avisa si venías del filtro), `n`/`p` recorren con wrap y `Enter` cierra y
  salta al panel en la línea real de la coincidencia.
- **Bandeja con edad.** `Prefijo+I` muestra cuánto lleva esperando cada panel,
  ordena lo más viejo primero dentro de cada grupo y detalla la actividad y la
  última línea del tab activo; los tabs ocultos dicen `sin vista`.
- **Redimensionar con mouse.** Arrastrar el borde interno de un tab reparte el
  espacio entre los dos paneles (`even-horizontal`, `even-vertical` y el
  principal de `main-*`), con un mínimo de una celda y resize del PTY recién al
  soltar; los ratios se guardan con `s` en `.harpe/mux-ratios.json`.
- **Flujo ODD en el cockpit.** `Prefijo+e` abre `flujo` con una fila por panel
  del tab activo: estado, siguiente paso, regla y si es decisión humana, más la
  evidencia y el bloque del paso; `y` copia el bloque sin ejecutarlo.
- **Routing proporcional.** `providers/v2` declara roles `worker`/`reviewer`; `e` sugiere un rol según nivel de revisión y tamaño del task, con el proveedor declarado y la fuente del tamaño. Es una sugerencia: no llama ni ejecuta.
- **RDD en el cockpit.** `Prefijo+e` muestra el candidato, nivel, lentes y acuse de cada panel, resuelto por worktree; `y` copia el comando de freeze o acuse y `P` compone con el candidato del panel.
- **RDD: congelar y acusar.** `review freeze/ack --approve` deja la revisión y el acuse atados al hash del candidato; `workflow` exige recibo y acuse del candidato actual, así que un recibo viejo ya no marca `listo`.
- **Proveedor local declarado.** `.harpe/providers.json` declara proveedor, modelo y endpoint; `e` y `K` lo muestran como `declarado`, con la clase `loopback`/`lan`/`remoto` y sin llamar al endpoint ni inyectar variables.
- **Compatibilidad de versiones.** El protocolo declara `PROTOCOL=1`, el daemon
  responde `server.info` con versión y protocolo, el mux avisa si el daemon es
  anterior y falla claro si es más nuevo; `harpe compat` informa binario,
  protocolo, daemon y schemas sin escribir nada.

### Cambiado

- `MAX_PANELS` pasa de 2 a 3 en el cliente y el daemon, con una única constante
  en `harpe_delegate`.
- El overlay de diff se extrae a `diff_overlay.rs` para que `G` y `C` compartan
  estado, teclas y render.
- La versión del workspace pasa a `0.2.0`; no hay cambios incompatibles de
  configuración ni de protocolo.

### Corregido

- Un id muerto en `harpe mux` ya no provoca pánico: sale con un mensaje y código
  1, y la muerte externa conserva el layout según `0080`.
- Un pegado multi-carácter con un overlay abierto ya no se filtra al panel del
  agente: entra al editor de la cola o se ignora, nunca se reenvía.
- Los archivos operativos de Harpe (`.harpe/`, `.harpe-delegation.md`,
  `.harpe-annotations.md`) dejan de aparecer como ruido en el diff.
- El guard resuelve junctions y symlinks antes de comparar, rechaza `.env ` con
  espacio final y un enlace roto no cae en la comparación léxica.
- Todas las escrituras propias (log crudo, relevo, anotaciones y audits) pasan
  por el guard antes de crear carpetas; los audits escriben con temporal+rename.
- `tasks update --advance/--pending` rechaza texto que parezca un secreto, igual
  que `tasks plan`.

### Calidad

- Paquete Windows `harpe-v0.2.0-windows-x86_64.zip` con checksum y seis archivos, verificado localmente; sin publicar ni firmar.
- Suite de **145 targets** con `fmt`, `clippy -D warnings`, `build --release` y
  `verify-all` en verde.
- Verificación manual en Windows con PTY real para cada pieza; los casos que el
  transporte no permite retener quedan cubiertos por tests de integración con
  daemon real.
- Sin dependencias nuevas, sin modelo, hooks ni configuración global; el daemon y
  el protocolo no cambian.

### Notas

- `0.2.0` queda preparada, **no publicada**: no hay tag `v0.2.0`, remote ni
  binarios. Se compila con `cargo build --release`.
- Windows con OpenCode sigue siendo la plataforma verificada a mano; macOS y
  Linux pasan CI, pero la verificación manual sigue pendiente.
- El modo remoto no entra: necesita transporte, autenticación y una segunda
  máquina para probarlo.
- La cola de mensajes vive en memoria del mux y sólo escribe en el panel cuando
  una persona encola o confirma el steer; `Prefijo+P` sigue siendo paste-only.

## [0.1.0] — 2026-12-02

Primera versión pública. Harpe está en MVP fase 1: no es apto para producción y
no publica binarios; se compila desde el código.

### Añadido

- **Servidor y PTY.** Daemon local sobre pipe, sesiones persistentes que
  sobreviven al cliente, `attach`, estadísticas, apagado ordenado y un único
  binario `harpe`.
- **Mux.** Paneles por sesión, tabs y workspaces, prefijo `Ctrl+B`, mouse, ciclo
  de layouts, panel de recursos, búsqueda en scrollback, copia de id/comando,
  ayuda, avisos efímeros e historial de avisos con detalle.
- **Organización del mux.** Mover el panel enfocado entre tabs y workspaces,
  reordenar el tab activo, renombrar tabs y workspaces, y crear un workspace
  nuevo con el panel enfocado.
- **Supervisión de agentes.** `harpe agents` con estado detectado, decisión
  pendiente, recursos del árbol de procesos, scrollback y notificaciones.
- **Flujo de proyecto.** Memoria en Markdown, tareas proporcionales, recibos de
  checks, estados derivados (`workflow state`, `next`, `handoff`, `prompt`),
  instrucciones por contexto, guardarraíles con deshacer, skills con convención
  verificada, revisión por niveles y perfil por panel.
- **Delegación.** Motivos nombrables, candidato real del working tree, selección
  de rutas y tarea en el formulario, worktree aislado, panel delegado con token,
  listado e inventario navegable, retiro desde el mux y desde el daemon,
  veredicto humano con nota, limpieza de residuos, rollback de `apply` y poda de
  inscripciones huérfanas de git.
- **Documentación.** README, guía de inicio paso a paso, CHANGELOG y las
  decisiones de diseño en `docs/decisions/`.

### Cambiado

- Primera versión pública: no hay cambios incompatibles previos que documentar.
- El release no incluye binarios ni instalador; la compilación es
  `cargo build --release`.

### Corregido

- El renderer no repinta instantáneas con versión anterior
  (`frames_skipped_stale`), lo que elimina el parpadeo y el test de overlay con
  timing frágil.
- Las líneas `remove` dejan de contar como delegaciones fantasma en
  `delegate value`.
- `delegate remove` limpia un residuo vacío sin `.git` cuando el audit registra
  la ruta, sin borrado recursivo.

### Calidad

- Suite de 110 targets con `fmt`, `clippy -D warnings`, `build --release` y
  `verify-all` en verde.
- Soak del flujo de delegación de 20 minutos con 4 agentes y de 60 minutos con 6
  agentes, ambos `OK` sin deriva de memoria, sesiones ni worktrees.
- CI en Windows, macOS y Linux para formato, clippy, tests y build de release.

### Notas

- MVP fase 1, no producción.
- Windows con OpenCode es la plataforma verificada a mano; macOS y Linux pasan
  CI, pero la verificación manual queda pendiente.
- Sin binarios publicados ni instalador en este release.
