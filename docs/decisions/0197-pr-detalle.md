# 0197 — Detalle de un PR bajo demanda en la home

Fecha: 2026-12-13
Estado: implementado; commiteado en `068c869` + `f81d1f4` + `522f3f6`

Base: `9602316` (0.33.0 publicada).

## Contexto

La 0.33 dejó en la home las listas cortas de PRs e issues y, del PR más reciente,
sus checks en la línea de la cabecera. Para ver la revisión, el `mergeable`, la
rama o los checks de otro PR había que abrir GitHub. Extender el batch para
detallar los cinco PRs de la lista multiplicaría el costo de cada refresh, que ya
está medido al límite.

La alternativa es pedir el detalle **sólo cuando alguien lo mira**: un clic, un
proceso `gh`, una respuesta propia. Eso pide un endpoint aparte, con su propio
presupuesto, su propia caché y su propio vocabulario de fallos.

## Decisión

### 1. Endpoint propio, no extender el batch

`GET /api/github/pull?project=<id>&number=<n>` responde
`harpe-github-pull/v1`. El batch de 0.33 no cambia: sigue con una sola llamada
por refresh y el PR más reciente como único detalle. El endpoint nuevo tiene su
ejecución (`spawn_blocking`), su mutex y su caché, así que un `gh pr view` lento
no bloquea `/api/state` ni el poll.

`project` sale de los proyectos que conoce el `serve` y nunca de un owner/repo
del cliente: el remoto se resuelve desde el proyecto, como en el batch. Un id
desconocido es `error` sin invocar a `gh`.

### 2. `gh pr view`, no GraphQL

`gh pr view <n> -R <owner>/<repo> --json number,title,state,isDraft,mergeable,reviewDecision,headRefName,url,statusCheckRollup`
es un proceso que ya devuelve el `statusCheckRollup` plano y con los campos que
el modal necesita. Repetir GraphQL obligaría a rearmar la paginación de
contextos y el rollup a mano, y a tocar la query del batch. El proceso va con
`GH_PROMPT_DISABLED`, sin pager, `NO_COLOR` y `GH_HOST=github.com`, `GH_REPO`
removido y `stdin` nulo.

En 0.34 no se pedía `detailsUrl`: el modal no linkeaba los logs de cada check y
la respuesta quedaba más chica. Desde 0.43 cada check de `items` expone su URL
de GitHub en `url`, leída de `detailsUrl` o `targetUrl`; ver
`docs/decisions/0205`.

### 3. Siempre 200 con el desenlace

Con token, el endpoint responde 200 para cualquier resultado de GitHub: el
desenlace viaja en `state`. Un proyecto o un número inválido (`number` fuera de
1..=1.000.000 o no numérico) es `error` y no invoca a `gh`; sin
`--allow-github` es `gated:true` con `state:"gated"` y tampoco invoca. Los 401 del
token y 405 de otro método vienen del middleware y del router de siempre y no son
desenlaces de GitHub.

Que sea 200 importa para la UI: el modal pinta la palabra del estado en vez de
pelear con un error HTTP, y la página no necesita distinguir un fallo de red de
un `sin permiso`.

### 4. `sin PR`

Se suma un estado al vocabulario: el PR que se cerró, se renombró o cambió de
número entre la lista y el clic. `gh` lo dice como
`Could not resolve to a PullRequest`, y el parser lo mapea a `sin PR` en vez de
dejarlo como `error` genérico. Es un desenlace esperado —la lista puede tener
unos segundos de vida—, no una falla de la pieza. Los demás estados conservan su
palabra: `sin gh` (no arranca), `sin sesión` (exit 4), `sin repo`, `sin remoto`,
`sin permiso` (403/insufficient/forbidden), `rate` (rate limit) y `error`.

### 5. Presupuesto de 3 s y caché de 30 s por PR

El detalle tiene un presupuesto propio de 3 s, que cubre la resolución del
remoto (300 ms como máximo) y el proceso `gh`. Al vencer se mata y se reapea el
hijo; el estado es `deadline`. La respuesta se cachea 30 s por
`(project, number)`, incluidos los fallos: reintentar el mismo PR enseguida
devuelve la misma palabra, también `rate`, `deadline` o `sin PR`. La caché poda
entradas vencidas cuando pasa de 32.

La medición del Programador da ~700 ms por clic, así que la caché de 30 s alcanza
para abrir y cerrar el modal sin volver a invocar a `gh`, y el presupuesto de 3 s
es un techo holgado para un `gh` lento.

### 6. El modal, y el botón no reemplaza al enlace

Cada fila de PR del bloque suma un botón `detalle`; el título sigue siendo el
enlace a GitHub (`target="_blank"`, `rel="noopener noreferrer"`) cuando la URL
es de GitHub. El botón no depende de la URL: pide el detalle por
`(project, number)`.

El modal `#pull-view` reusa la caja y el estilo de los otros modales y muestra:
«cargando…», y después `estado · revisión` más `borrador` y `mergeable` (en
minúsculas; `UNKNOWN` se omite), el título, `rama: <head>`, el enlace a GitHub,
la lista de checks con su estado y una nota si están recortados. Se cierra con
el botón, `Esc` o un clic afuera. El poll no lo toca: no hay un repintado de
lista que pueda cerrarlo ni pisarlo.

A 390 px el texto largo envuelve (`overflow-wrap: anywhere`) y la caja scrollea
(`max-height: 90vh; overflow: auto`), así que 20 checks entran sin ensanchar la
página.

### 7. Límites de texto y checks

- Título ≤120 caracteres (el mismo `title_of` del batch) y rama ≤80, sin
  controles.
- `checks.items` ≤20, con nombre ≤80 (se usa `name` o `context`; si no hay,
  `check`).
- `checks.total` y los cuatro conteos se calculan sobre **todos** los checks del
  PR; `items` recorta la visualización y `truncated` avisa.
- `url` sólo `https://github.com/` y ≤512; otra cosa es `null`.
- Sin `detailsUrl` como campo del PR (la URL de cada check va en
  `checks.items[].url` desde 0.43; ver `docs/decisions/0205`), sin stderr, sin
  token, sin rutas y sin remoto en la respuesta.

## Alcance

- Un endpoint, un schema, un modal y un botón por fila de PR.
- Sin escritura, sin flags nuevos, sin cambios en `harpe-github/v1`, en el batch,
  en `PROTOCOL` ni en el daemon.
- Fuera de alcance: abrir el PR o sus checks desde Harpe, logs de checks,
  comentarios, reviews y cualquier otra escritura.

## Tests y verificación (Windows, 2026-12-13)

- `serve`: el detalle bajo demanda devuelve schema y campos; la segunda consulta
  no lanza otro proceso (caché de 30 s); el token es obligatorio; el gate no
  invoca a `gh`; proyecto desconocido, número 0, fuera de rango o no numérico dan
  `error` sin invocar; `sin PR` sale del mensaje de `gh`; exit 4 da `sin sesión`;
  un `gh` lento se corta a los 3 s y se reapea.
- `home_ui`: el botón `detalle` por PR junto al enlace con `target=_blank`; el
  modal muestra estado, revisión, borrador, el check fallido, los 20 checks, la
  nota de recorte, un título y una rama largos sin ensanchar; `Esc` lo cierra; a
  390 px el botón sigue visible.
- `home`: la caja del modal declara `max-height: 90vh`, `overflow: auto` y
  `overflow-wrap: anywhere`.

## Consecuencias

- Ver el detalle de un PR deja de requerir abrir GitHub, sin sumar costo al
  refresh ni al poll.
- El batch queda con un solo detalle y el clic paga lo suyo: la home sigue
  respondiendo aunque `gh` esté lento.
- El vocabulario de estados cubre el caso real de un PR que cambió entre la
  lista y el clic, que antes habría sido un `error` sin explicación.

## Límites

- **La caché guarda los fallos.** Un `rate` o un `deadline` se repite durante
  30 s; para forzar una lectura nueva hay que esperar esa ventana (no hay
  `refresh` en este endpoint).
- **`sin PR` es esperado.** La lista puede estar vieja; el modal lo dice y no
  ofrece reintentar.
- **Checks ≤20.** Los conteos son completos, pero la lista no: no hay paginado ni
  logs de cada check.
- **Enlaces de checks (actualizado en 0.43).** Cada check de `items` puede traer
  su `url` de `https://github.com/`; el PR sigue sin `detailsUrl` propio, y la
  respuesta no lleva logs ni stderr ni datos del remoto. Ver
  `docs/decisions/0205`.
- **Sólo `github.com`.** Un remoto de otro host es `sin remoto`; una URL que no
  sea de GitHub no se devuelve.
- **Un `gh` lento es `deadline`.** El presupuesto de 3 s corta y reapea; no se
  reintenta solo.
