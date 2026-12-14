# 0200 — Detalle de un issue bajo demanda en la home

Fecha: 2026-12-14
Estado: implementado; commiteado en `d2bf994` (servidor), `93a365d` (web y docs) y `e35ae00` (vuelta 1)

Base: `770a568` (0.36.0 publicada).

## Contexto

La 0.33 dejó en la home las listas cortas de PRs e issues; la 0.34 agregó el
detalle de un PR bajo demanda (`/api/github/pull`, decisión 0197). Los issues
sólo mostraban número, título y enlace: para ver el cuerpo, las etiquetas, el
autor o el motivo de cierre había que abrir GitHub.

## Decisión

### 1. Espejo del detalle de PR

`GET /api/github/issue?project=<id>&number=<n>` responde
`harpe-github-issue/v1` con `{schema, project, number, state, gated, issue}`.
El gate `--allow-github` va primero (`gated:true`, `state:"gated"`, `issue:null`,
sin invocar `gh`); después `number` (1..=1.000.000) y el proyecto por id exacto
en `app.projects` (desconocido o número inválido → 200 `state:"error"`, sin
`gh`). Con token válido es siempre 200 y el estado viaja en el JSON; 401 sin
token y 405 con otro método los pone el router. El `serve` sigue sin
escribir y el batch de 0.33 no cambia.

Un `gh issue view <n> -R <owner>/<repo> --json
number,title,state,stateReason,url,author,labels,body` por clic, con el mismo
entorno fijo y kill+reap que `run_pr_view`; los dos comparten `run_view` y el
presupuesto de 3 s (`ISSUE_BUDGET_MS = PULL_BUDGET_MS`). El handler usa
`spawn_blocking` y un `Mutex<IssueCache>` propio: un `gh issue view` lento no
bloquea el detalle de PR ni `/api/state`.

### 2. Caché genérica de 30 s

`PullCache` pasó a `DetailCache<T>` con alias `PullCache` e `IssueCache`: 30 s
por `(project, number)`, fallos incluidos, poda al pasar 32 entradas. Así un
`sin issue`, un `rate` o un `deadline` no lanzan otro proceso en los 30 s
siguientes; pasada esa ventana se repite.

### 3. Vocabulario y PR disfrazado

`ok`, `sin issue`, `sin gh`, `sin sesión` (exit 4), `sin repo`, `sin remoto`,
`sin permiso` (403/insufficient/forbidden), `rate`, `deadline`, `error`,
`gated`. `sin PR` sigue siendo sólo del endpoint de PR. `sin issue` cubre
`Could not resolve to an issue or pull request` y el PR disfrazado: `gh issue
view` resuelve pull requests con exit 0 (`url` con `/pull/`, `state:"MERGED"`).

El PR disfrazado se detecta por **segmento** de la URL, no por subcadena:
`https://github.com/<owner>/<repo>/pull/<n>` tiene que tener cuatro segmentos,
el tercero `pull` y el cuarto numérico. Si es así, se responde `sin issue` con
`issue:null` antes de armar el detalle. Un issue de un repositorio llamado `pull`
(`https://github.com/o/pull/issues/5`) es un issue normal; un PR dentro de ese
repo (`https://github.com/o/pull/pull/12`) sigue siendo `sin issue`. Los issues
cerrados son `ok` con `state:"CLOSED"`. Nunca viajan stderr, token, rutas ni el
remoto.

### 4. Saneado y topes

Título con `title_of` (≤120); `state` sólo OPEN/CLOSED, resto `UNKNOWN`;
`stateReason` COMPLETED/NOT_PLANNED/REOPENED → `completado`/`no planificado`/
`reabierto`, vacío o raro → `null`; `author.login` sin controles y ≤40;
etiquetas sin controles, `trim`, vacías descartadas, ≤50 cada una, hasta 10
(`labelsTruncated` si había más); cuerpo con `\r\n`/`\r` → `\n`, controles salvo
`\n` y `\t` → espacio, `trim`, ≤2000 caracteres (`bodyTruncated` si se cortó),
vacío → `null`; `url` con `github_url` (≤512, sólo `https://github.com/`). El
HTML o Markdown del cuerpo viaja literal.

### 5. UI: botón por issue y modal propio

Cada fila de `#github-issues` suma un botón `detalle` (`.issue-open`, tooltip
`detalle del issue #<n>`); las filas de PR conservan `.pull-open` y el enlace
`target="_blank" rel="noopener noreferrer"`. El modal `#issue-view` es propio
(no reusa `#pull-view`), con `.modal-box` compartido (`max-height: 90vh;
overflow: auto; overflow-wrap: anywhere`). `openIssue` pide el detalle y
`paintIssue` arma todo con `el()`/`textContent` (nunca `innerHTML`): estado,
motivo y `por <author>`; título; etiquetas; `abrir en GitHub` sólo si la URL
empieza con `https://github.com/`; cuerpo en `p.issue-body` (`white-space:
pre-wrap; overflow-wrap: anywhere`) o `sin cuerpo`; y las notas de recorte.
Sin `issue`, una línea con el estado (`sin issue`, `deadline`, `gated`, …).
Cierra con botón, `Esc` y clic de fondo; el poll no lo toca y con el modal
abierto los atajos de la página no disparan.

Una secuencia (`issueSeq`) hace que gane el último clic: `openIssue` la
incrementa y sólo pinta (también en el `catch`) si sigue siendo la suya;
`closeIssue` la incrementa para invalidar respuestas en vuelo. El detalle de PR
no tiene esa guarda; queda como sugerencia abierta del Reviewer, refinamiento
aparte.

## Límites

- **Sin `detailsUrl` ni fechas, comentarios o autores múltiples.** Sólo lo que
  el modal muestra; el resto queda en GitHub.
- **El detalle de un issue no refresca el batch.** Como el de PR: es una
  lectura puntual con su propia caché de 30 s.
- **Los fallos se cachean 30 s.** Un `sin issue`, un `rate` o un `deadline` se
  repiten durante esa ventana; no hay `refresh` en este endpoint.
- **Un cuerpo gigante da `error`.** El stdout de `gh` se lee capado a 1 MiB
  (`OUTPUT_LIMIT`); si el JSON lo supera, no parsea y el estado queda `error`.
- **El `\t` se conserva.** En el cuerpo se permiten `\n` y `\t`; el resto de los
  controles pasa a espacio. Un tabulador se muestra como texto (con
  `white-space: pre-wrap`), no es un bug ni se normaliza a espacios.
- **El estado de un issue cerrado como "no planificado"** se muestra con su
  palabra (`no planificado`), no con un ícono.
- **`issueSeq` y el ancho a 390 se validaron a mano.** El harness no evalúa JS:
  la carrera de dos clics se revisó con respuestas retenidas por CDP y el
  `scrollWidth` a 390 lo midió el Tester por CDP (`390/390`, modal `356/356`,
  cuerpo `356/356`). No hay test automatizado de esas dos cosas.
- **El detalle de PR no tiene guarda de secuencia.** La sugerencia del Reviewer
  queda abierta para un refinamiento aparte.

## Verificación

- `cargo test -p harpe-tui --lib issue`, `--test serve github_issue`,
  `--test home_ui home_opens_the_issue_detail_and_closes_with_escape` y
  `home_issue_modal_shows_the_state_word`, más `issue_body_wraps_long_text` en
  `home`.
- Suite completa: `lib`, `serve`, `home_ui`, `browser`, `layout_store`,
  `fmt --check`, `clippy -D warnings`, `build --release` y `verify-all`.
- Manual con `serve --allow-github`: issue con etiquetas y cuerpo largo, uno
  cerrado, uno inexistente, un PR disfrazado, un repo llamado `pull`, la carrera
  de dos clics con CDP y 390 px (`scrollWidth` 390/390).
