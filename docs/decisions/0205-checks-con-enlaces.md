# 0205 — Enlaces a los detalles de cada check en el modal de PR

Fecha: 2026-12-16
Estado: implementado; commiteado en `28bf0a3` (servidor y tests) + `8652dc5` (modal y fix de test)

Base: `19a97f9` (0.42.0).

## Contexto

La 0.34 agregó el detalle de PR bajo demanda y decidió, en la 0197, no pedir
`detailsUrl`: el modal mostraba `checks.items[{name, state}]` como texto y los
logs de cada check quedaban en GitHub. Ese límite se revisa acá: el
`statusCheckRollup` de `gh pr view` ya trae, por nodo, `detailsUrl` (CheckRun) o
`targetUrl` (StatusContext), así que exponer la URL de cada check no cuesta un
proceso, una query ni un campo más en `PULL_FIELDS`. Sólo hacía falta decidir
qué se expone, con qué filtro y cómo se pinta.

## Decisión

### 1. `url` aditivo por check, desde `detailsUrl` o `targetUrl`

`CheckItem` suma `url: Option<String>`, serializado como `"url"` string o `null`,
para cada uno de los hasta 20 checks de `items`. La fuente es
`item.get("detailsUrl").or_else(|| item.get("targetUrl"))`, filtrada con el
`github_url` existente: sólo `https://github.com/` de hasta 512 bytes y sin
controles. Cualquier otra cosa —otro host, `http`, más de 512, un control o
ausente— queda `null`.

- **Revisión del límite de 0197.** La 0197 decía “sin `detailsUrl`” porque el
  modal no linkeaba los logs de cada check. Desde 0.43 el campo sigue sin ser un
  `detailsUrl` del PR, pero la URL de cada check de `items` viaja como `url`
  aditiva. La decisión vieja se actualiza con una remisión a esta; no se
  reescribe.
- **Sólo `github.com`.** Es la misma política del resto del repo (remotos, URLs
  de PR e issues, enlaces de autores): abrir hosts externos desde el modal
  exigiría una decisión de seguridad aparte. Una URL de CircleCI o de un host
  raro queda `null` y se muestra como texto.
- **Sin espacios endurecidos.** Se reusa `github_url` tal cual: no rechaza
  espacios interiores, igual que el resto de las URLs de la home. Endurecerlo
  sería otro cambio, con sus propios tests.
- **Nada más cambia en el detalle.** `PULL_FIELDS` y el `gh pr view` son los
  mismos (`detailsUrl`/`targetUrl` ya vienen dentro de `statusCheckRollup`); la
  caché de 30 s, el presupuesto de 3 s, `checks.state`/conteos/`total`/
  `truncated`, `checks: null` en error y `harpe-github-pull/v1` aditivo quedan
  igual. Tampoco hay `workflowName`, fechas ni logs en la respuesta.

### 2. Formas reales y borde anotado

Medido con `gh` real: `cli/cli#15341` devuelve CheckRuns con `detailsUrl` y sin
`targetUrl`; un StatusContext (visto en `k8s#145008`) trae
`[__typename, context, startedAt, state, targetUrl]` y **no** trae
`detailsUrl`. Por eso `detailsUrl` tiene prioridad y `targetUrl` es el fallback.

Borde que hoy no ocurre con `gh` pero que queda anotado: si un nodo trajera
`"detailsUrl": null` y un `targetUrl` válido, `Option::or_else` no cae a
`targetUrl`, porque la clave `detailsUrl` existe y su valor es `null`. No es un
bug actual (CheckRun trae `detailsUrl`, StatusContext lo omite), y si alguna vez
`gh` lo devuelve así habrá que cambiar el `or_else` por una comprobación de
`as_str()`.

### 3. UI: el nombre como enlace, nunca HTML

`paintPull` arma el encabezado de cada check como
`${state} · ` (nodo de texto) seguido del nombre: si `check.url` empieza con
`https://github.com/`, `el("a", check.name)` con `href`, `target="_blank"` y
`rel="noopener noreferrer"`; si no, `document.createTextNode(check.name)`. Es
una segunda guarda en el cliente aunque el servidor ya filtró, y no se usa
`innerHTML` en ningún camino.

Se conserva todo lo demás: `receipt-check.ok|fallo`, la nota
`checks recortados; el PR tiene más`, el enlace `abrir en GitHub` del PR,
`Esc`, el clic afuera, el cierre por botón y el layout a 390. La única regla CSS
nueva es `.receipt-check .receipt-head a { color: var(--accent); }`.

En `home_opens_the_pull_detail_and_closes_with_escape`, el selector
`#pull-body .receipt-check.ok .receipt-head a` oculto vale para su fixture
(los checks `ok` de ese fixture no tienen URL de GitHub); con un check `ok` con
URL de GitHub el modal sí muestra el enlace.

### 4. Fix del flake de foco en `home_ui` (sólo test)

`home_search_esc_clears_and_the_terminal_keeps_the_slash` fallaba a veces en
Windows CI: el primer bloque escribía en `#search-input` y clickeaba el árbol
mientras el WebSocket del terminal todavía podía abrir; el `onopen` de
`terminal-core.js` llama `term.focus()` y le robaba el foco a la caja de
búsqueda. El primer bloque agrega `--wait-text "conectado"` después de los
`--wait-selector` y antes de `--click "#tree"`, igual que el segundo bloque.
Conserva `--press "/"`, `--expect-selector "#search-input:focus"`,
`--press "Escape"` y `--expect-selector "#search-results[hidden]"`. No se toca
`home.js` ni `terminal-core.js`: el autofoco del terminal y `guardMenuFocus`
quedan como estaban.

## Alcance

- `serve/github.rs` (`CheckItem.url` y el `pull_checks` que lo lee),
  `assets/home.js` (encabezado del check en `paintPull`), `assets/home.css` (una
  regla) y tests en `serve.rs`, `support/mod.rs` (`pull_with_checks`) y
  `home_ui.rs` (el test del modal y el `--wait-text` del flake).
- Sin cambios en `serve/mod.rs`, `main.rs`, `browser/`, `home.html`, `Cargo.*`,
  `PROTOCOL`, el daemon ni `support::pull`.
- Fuera de alcance: logs de checks dentro de Harpe, `workflowName`, fechas,
  enlaces a hosts externos y cambios en la caché o el presupuesto.

## Tests y verificación (Windows, 2026-12-16)

- `pull_detail_parses_and_caps_the_checks` (ampliado, sin `#[test]` nuevo):
  CheckRun con `detailsUrl` de GitHub → URL; host ajeno → `null`; StatusContext
  con `targetUrl` de GitHub → URL; sin URL → `null`; con ambos gana
  `detailsUrl`; `http://` → `null`; más de 512 → `null`; control → `null`; los
  extras sin `detailsUrl`/`targetUrl` en el fixture quedan `null`; 20 de 28 y
  `truncated`.
- `serve`: `github_pull_detail_is_on_demand_and_cached` usa
  `support::pull_with_checks` con un CheckRun `lint` con `detailsUrl` de GitHub
  y un StatusContext `test` con `targetUrl` de CircleCI → `null`; nombres,
  reporte, caché y número de llamadas intactos.
- `home_ui`: `home_opens_the_pull_detail_and_closes_with_escape` espera el enlace
  de `test` (fallido) con `target=_blank`, `rel="noopener noreferrer"` y href de
  GitHub, `fail · test` y `ok · check 03` como texto, el enlace del PR, el tope
  de 20, `Esc`, clic afuera y 390.
- Manual con CDP (20 checks): `lint` y `ctx` son `<a>` con href de GitHub;
  `both` apunta a `detailsUrl`; `http`, `evil`, `long`, `ctrl` y `sinurl` son
  texto sin `<a>`; `extra 19` con link; nota de recorte y enlace del PR
  intactos; sin HTML creado; `Esc`, `(4,4)` y el botón cierran; a 390×844
  documento 390/390, caja 356/356, caja 758/1167 con `scrollTop 409 = maxScroll`,
  check 20, nota y link visibles.
- `gh` real: `cli/cli#15341` → 955 ms, `state: "ok"`, 20 ítems de 32
  (`truncated: true`), 20 con URL de GitHub y 0 inválidas; segundo GET 20 ms
  (caché). Forma de StatusContext verificada con `k8s#145008`.
- Flake: el test aislado 5/5 en Windows (9,12–9,29 s en el Tester, 9,00–9,31 s en
  el Programador) con `--wait-text "conectado"`.
- `fmt`, clippy `--workspace --all-targets -- -D warnings` y `build --release` en
  0; `lib` 453/453; `serve` 81/81; `home_ui` 60/60 (763,77 s; 702,37 s);
  `browser` 13/13 (108,01 s; 106,26 s); `layout_store` 7/7; `verify-all`
  160/160; sin LNK1104 en la corrida del Tester.

## Consecuencias

- Desde el modal de un PR se llega a los detalles de cada check de GitHub sin
  salir de Harpe ni copiar el nombre a mano, con el mismo patrón de enlace
  externo seguro que el resto de la home.
- El contrato crece de forma aditiva y sin costo: no hay proceso ni consulta
  nuevos, y los clientes viejos ignoran `url`.
- La 0197 queda revisada y enlazada; el “sin `detailsUrl`” pasa a significar
  “sin `detailsUrl` del PR; la URL de cada check va en `items[].url`”.

## Límites

- **URLs externas sin enlace.** Una URL de otro host, `http` o ausente queda
  `null`; no se abren hosts externos desde el modal.
- **Sin `workflowName` ni fechas.** El modal no agrega metadata extra de los
  checks; tampoco hay logs dentro de Harpe.
- **`github_url` no endurece espacios.** Igual que en el resto del repo, una URL
  con espacios interiores que empiece con `https://github.com/`, mida ≤512 bytes y
  no tenga controles pasa el filtro.
- **`"detailsUrl": null` + `targetUrl` válido** no cae al `targetUrl` por el
  `or_else`; hoy `gh` no lo produce (omite la clave en StatusContext).
- **El fix del flake es del test.** El autofoco del terminal y
  `guardMenuFocus` no cambian.
- **La forma StatusContext con `targetUrl` de GitHub** está cubierta por
  unitario y fixture; con `gh` real se vio StatusContext con `targetUrl` de un
  host distinto (k8s) y CheckRuns de GitHub en `cli/cli#15341`.
