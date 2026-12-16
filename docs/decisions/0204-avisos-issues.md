# 0204 — Avisos de issues y detalles en las listas

Fecha: 2026-12-16
Estado: implementado; commiteado en `ba0c0fd` + `7e511d1` + `3559f63`

Base: `2c9b923` (0.41.0).

## Contexto

La 0.30 avisaba cambios del PR abierto; la 0.33 sumó listas de PRs e issues a
`/api/github`. Los issues no avisaban nada: un issue nuevo, cerrado o reabierto
sólo se veía abriendo la home. La pieza agrega avisos de escritorio para issues
reutilizando el switch `avisos`, el cooldown de 10 s y la cola de `/avisos.js`,
con una fuente aditiva en el batch: `issues_recent`.

De paso se cierran dos detalles de las listas (`(borrador)` y notas de recorte
independientes) y dos observaciones Bajas del harness de 0.41.

## Decisión

### 1. Contrato aditivo en el batch: `issuesRecent`

Cada proyecto suma un alias en la misma llamada batcheada:

```text
issuesRecent: issues(first: 5, orderBy: {field: UPDATED_AT, direction: DESC}) {
  nodes { number state createdAt closedAt updatedAt }
}
```

- **Una llamada, un alias por proyecto.** Hasta ocho proyectos, con el mismo
  presupuesto (4,2 s del total y 4,0 s para `gh`, con elegibilidad de 500 ms y
  reserva de 50 ms) y la misma caché de 60 s. Con ocho repositorios reales en
  reposo el batch se midió en 1,45–1,9 s: entra sin tocar presupuestos.
- **`issues_recent` en la respuesta.** Campo aditivo en cada fila: hasta cinco
  nodos `{number, state, createdAt, closedAt, updatedAt}`. `state` sólo
  `OPEN`/`CLOSED`; un nodo con otro estado o sin número se descarta. Los
  timestamps se guardan sólo si son strings de 1 a 32 caracteres ASCII
  alfanuméricos o `- : + .`; si no, `null`. Sin títulos, sin total y sin URLs.
- **`[]` y degradación.** En un reporte que no es `ok` o si el alias falta,
  `issues_recent: []`. Un error de GraphQL bajo `issuesRecent` se trata igual que
  uno bajo `issues`: `issues_error` con la palabra del estado, `issues` e
  `issues_recent` vacíos, totales en 0, `partial: true`, y `pull`/`pulls`
  conservados.
- **Por qué no otras formas.** Dos alias (`issues` + `issuesRecent`) con
  `first: 10` duplicarían nodos y costo sin necesidad: cinco alcanzan para una
  ventana de delta y el total ya lo da `issues`. Una lista sólo de abiertos no
  permitiría ver cierres ni reaperturas. Y separar la consulta en otra llamada
  rompería la regla de una sola llamada por refresh.

### 2. `createIssueAvisos`: ventana, línea base y marcas

El módulo de `/avisos.js` suma `createIssueAvisos({ now, notify, getEnabled,
projectName, cooldown })` con `feed(data)` y `clearPending()`. Comparte el mismo
`noticeCooldown` de la bandeja y los PRs: un solo aviso por cooldown, con los
textos unidos y recortados a 120 caracteres.

Estado por proyecto:

- `known`: `Map` número → `OPEN`/`CLOSED` de la última foto buena, con **LRU de
  200** entradas.
- `max`: el mayor `updatedAt` de la última foto buena. Una ventana vacía no
  pisa el `max` anterior.
- `reached(timestamp, max)`: un timestamp prueba un evento sólo si es string y,
  o bien `max === null` (no hay piso), o bien es estrictamente mayor que `max`.

Reglas de evento:

- `OPEN` con previo `CLOSED` → `reabrió`; `OPEN` sin previo y
  `reached(createdAt, max)` → `nuevo`.
- `CLOSED` con previo `OPEN` → `cerró`; `CLOSED` sin previo y
  `reached(closedAt, max)` → `cerró`.
- Los eventos de abiertos se emiten antes que los de cerrados.
- Texto: `proyecto · issue #n · nuevo|cerró|reabrió`.

Ciclo de vida:

- La primera respuesta con nodos vivos siembra la línea base sin avisar
  (`primed`); un proyecto que aparece después se siembra solo (baseline y sin
  aviso).
- `gated: true` resetea `primed`, olvida los estados y descarta lo pendiente: al
  encender el gate, la primera respuesta vuelve a sembrar.
- Un proyecto que desaparece de `projects` se olvida; uno cuyo `state != "ok"`,
  con `issues_error` o con `issues_recent` no-array **no toca** su estado ni
  avisa (misma idea que `PR_UNAVAILABLE` para el PR).
- Con el switch apagado (`getEnabled()` falso) los eventos se consumen sin
  encolar; apagar llama `clearPending()`. `issues_error` nunca se interpreta como
  “cerraron todos”.

### 3. Vuelta 1: el piso inicial

El caso de un proyecto que arranca con `issues_recent: []` (`max: null`) se
corrigió en `3559f63`: un `max` nulo significa **sin piso**, no “nada alcanza”.
Así, el primer issue nuevo o cerrado con timestamp avisa aunque la línea base
estuviera vacía; con `max` fijado, sigue valiendo `timestamp > max`. Cuatro casos
nuevos del harness lo fijan (`open-sin-piso`, `closed-sin-piso`, `sin-fecha`,
`max-fijado`).

### 4. D-small: detalles en las listas

- La fila de un PR en borrador dice `PR #n (borrador) título`.
- El bloque de listas anota `issues N de total` y `PRs N de total` (con
  `pulls_total`/`issues_total`) cuando la lista correspondiente viene recortada.
  Las notas son **independientes**: si falla la conexión de issues, se anota
  `issues <estado>` y no su recorte, pero un recorte de PRs se sigue anotando en
  el mismo texto unido con ` · ` (`repo: issues rate · repo: PRs 2 de 12`). La
  vuelta 1 corrigió que la nota de PRs quedara anidada en el `else` de
  `issues_error`. Sin notas, `#github-lists-note` queda oculta; con
  `github: off`, igual que antes.
- La firma de repintado de `paintLists` incluye ahora `draft` de cada PR, los
  totales y los `truncated`, para no quedarse con una lista vieja cuando cambia
  sólo el recorte o el borrador.

### 5. Fixes Baja del harness de 0.41

- `HARPE_GH_BARRIER` queda sólo en el test de paralelismo
  (`github_comments_barrier_harness`); el resto de los tests de comentarios no
  lleva barrera.
- Los inválidos de `--click-at` salen de `skip_without_browser` y corren siempre
  (probados con `HARPE_BROWSER` apuntando a un ejecutable inexistente).

## Alcance

- `serve/github.rs` (query, `IssueRecent`, `issues_recent`, degradación de
  `issuesRecent`), `assets/avisos.js` (`createIssueAvisos`), `assets/home.js`
  (instancia, wiring en `loadGithub`, `(borrador)`, notas y firma), y tests en
  `serve.rs`, `home_ui.rs`, `browser.rs` y `scripts/avisos-queue.mjs`.
- Sin cambios en `tests/support/mod.rs`, `serve/mod.rs`, `main.rs`, `browser/`,
  `home.html`, `home.css`, `Cargo.*`, `PROTOCOL` ni el daemon.
- Fuera de alcance: avisos de comentarios o revisiones, títulos o fechas en el
  aviso, historial de issues, sonido propio y cambios de presupuesto.

## Tests y verificación (Windows, 2026-12-16)

- `serve/github.rs`: `query_asks_for_recent_issues_per_project` (ocho alias
  `issuesRecent`, `first: 5`, `UPDATED_AT DESC` y los seis campos; `issues` y
  `totalCount` intactos), `issue_recent_parses_states_and_timestamps` (sólo
  OPEN/CLOSED, timestamps válidos, nodos inválidos fuera, máximo cinco, alias
  ausente y fallback al array normalizado) y
  `parse_batch_degrades_only_the_issue_aliases`.
- `serve`: `github_lists_recent_issues_additive_fields` y el caso degradado con
  `issues_error` conservando `issues_recent/[]`, `pulls` y `pull`, con una sola
  llamada y caché de 60 s.
- `home_ui`: `home_js_wires_issue_notices_in_order`; listas con `(borrador)`,
  notas de recorte y notas independientes.
- `node scripts/avisos-queue.mjs`: 54 casos (28 previos, 22 de issues y 4 de la
  vuelta 1).
- Manual: fixture de cinco nodos con OPEN/CLOSED, timestamps `null`/`+03:00`/
  `.123Z`, descarte de `#42 MERGED` y `#46` por tope, fixture viejo sin alias →
  `[]`; error `RATE_LIMITED` en `["p0","issuesRecent"]` → `partial: true`,
  `issues_error: "rate"`, `issues`/`issues_recent` vacíos y `pulls`/`pull`
  presentes; 1 llamada y caché de 60 s. Con `Notification` instrumentado:
  primera carga 0 avisos; snapshot con nuevo y cerrado → un aviso
  `repo · issue #41 · nuevo\nrepo · issue #40 · cerró`; el pendiente sale tras el
  cooldown (10,6 s); apagado consume y al reactivar no repite; un error no avisa
  ni pisa el estado y al recuperar avisa `#44 cerró`.
- Listas: `PR #9 (borrador) otra cosa`, `PR #12 arregla el poll`,
  `repo: issues 1 de 7`, `repo: PRs 2 de 12` y el combinado
  `repo: issues rate · repo: PRs 2 de 12`.
- `HARPE_GH_BARRIER` sólo en el paralelo; inválidos de `--click-at` con
  `HARPE_BROWSER` inexistente pasan (1 passed en 0,18 s); `browser` 13/13 con
  navegador.
- `fmt`, clippy `--workspace --all-targets -- -D warnings` y `build --release` en
  0; `lib` 453/453; `serve` 81/81; `home_ui` 60/60; `browser` 13/13;
  `layout_store` 7/7; `verify-all` 160/160.

## Consecuencias

- Los issues recientes avisan con el mismo switch, la misma cola y el mismo
  cooldown que la bandeja y los PRs: un solo lugar para silenciarlos.
- El contrato queda aditivo en la respuesta que ya existía; el costo es un alias
  más en la misma llamada.
- Las listas dicen cuándo un PR es borrador y cuántos quedaron afuera, sin
  mezclar la falla de issues con el recorte de PRs.

## Límites

- **Ventana de cinco issues por `UPDATED_AT`.** Más de cinco cambios entre dos
  snapshots pueden perder eventos; la reapertura de un issue que nunca estuvo en
  la ventana no se puede probar. La memoria es un LRU de 200.
- **Comparación de timestamps como strings ISO.** Los timestamps de GitHub
  vienen en UTC; un fixture con un offset distinto (`+03:00`) no se normaliza y
  se compara como texto.
- **Un issue sin timestamp no dispara el aviso de ventana vacía.** Con
  `max: null`, hace falta `createdAt`/`closedAt` string.
- **`issues_error` nunca significa “cerraron todos”.** Una vuelta con error no
  genera avisos ni toca el estado; el siguiente snapshot bueno calcula el delta.
- **El sonido del SO no se verificó.** `showNotice` ejecuta
  `new Notification(text)`; en la prueba manual se instrumentó esa llamada.
- **Preexistente:** con ocho proyectos reales y carga fuerte, 2 de 6 consultas
  dieron 1–2 filas `deadline` por la tajada de elegibilidad de 500 ms; en reposo
  3/3 ok (1907/1643/1794 ms). Los presupuestos no se tocaron.
- **Siguen manuales:** `scrollWidth` a 390 y la carrera de dos clics de los
  modales; `--click-at` no espera a que haya un elemento en el punto.
