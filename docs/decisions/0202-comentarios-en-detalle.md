# 0202 — Comentarios en los modales de issue y PR

Fecha: 2026-12-15
Estado: implementado; commiteado en `f38c941` (servidor) + `9a5cedf` (web y tests)

Base: `b1e1a90` (hashes de 0.39.0).

## Contexto

Los modales de detalle de issue (0.37) y de PR (0.34) ya mostraban estado,
revisión/etiquetas, autor, cuerpo/checks y enlaces. Faltaba la conversación: para
leer los últimos comentarios había que ir a GitHub. La pieza agrega esos
comentarios sin sumar una llamada secuencial al presupuesto de 3 s que ya usan
los dos detalles.

## Decisión

### 1. Campo `comments` aditivo en los dos reportes

`GET /api/github/issue` y `GET /api/github/pull` suman `comments`. Los schemas
siguen siendo `harpe-github-issue/v1` y `harpe-github-pull/v1`: `issue`, `pull` y
`checks` no cambian y un cliente viejo ignora el campo nuevo.

- En cualquier reporte con `state != "ok"` (gate, inválido, `sin issue`, `sin
  PR`, `deadline`, `sin permiso`, …) `comments` es `null`.
- En `ok`, `comments` es `{state, total, truncated, items}`:
  - `items` tiene hasta 5 comentarios en orden cronológico (los últimos),
    cada uno `{author|null, body|null, bodyTruncated, minimized, url|null}`.
  - `total` sale del `totalCount` de GraphQL (0 si falló la consulta) y
    `truncated = total > items.len()`.

### 2. Fuente: GraphQL acotado, no `gh view --json comments` ni REST

Se usa una consulta GraphQL propia sobre `repository.issue/pullRequest`:

```text
comments(last: 5) { totalCount nodes { author { login } body url isMinimized } }
```

vía `gh api graphql -f query=…`. Se descartaron:

- **`gh <kind> view --json comments`**: trae el hilo completo. Medido con un
  issue real (231 comentarios), tardó 3,66 s y superaba el presupuesto de 3 s:
  el detalle entero caía en `deadline`.
- **REST**: devuelve los comentarios más viejos y exige paginar para llegar a
  los últimos.

`last: 5` con `totalCount` da lo que el modal muestra y el total para saber si
hay más. El costo medido con la consulta nueva es de ~630 ms para un issue y
~990 ms para un PR.

### 3. En paralelo, con el mismo presupuesto y la misma caché

La consulta de comentarios corre en `std::thread::scope` junto con el
`gh issue/pr view` que ya hacía el detalle. Las dos reciben el restante del
presupuesto de 3 s (el mismo que 0.39 fijó para el detalle) y las dos se guardan
bajo la misma entrada de la caché de 30 s por `(project, number)`: un clic paga
un `gh view` y un `gh api graphql` en paralelo, y el segundo clic sobre el mismo
PR o issue no lanza ninguno. Los fallos también se cachean; la poda sigue al
pasar 32 entradas.

Si el `gh view` del detalle vence, el reporte es `deadline` con `comments: null`
(no se devuelve un detalle parcial con comentarios). Si el detalle sale `ok` y
los comentarios fallan, el detalle se conserva.

### 4. Fallos por bloque

La consulta de comentarios clasifica igual que el resto: `sin gh` (no arranca),
`sin sesión` (exit 4), `sin permiso` (`FORBIDDEN`, `INSUFFICIENT_SCOPES`,
`UNAUTHORIZED`, `NOT_FOUND`), `rate` (`RATE_LIMITED`, `RATE_LIMIT`), `deadline` y
`error` (vacío, sin JSON o sin nodo). Con el detalle `ok` y comentarios fallidos,
el reporte queda `state:"ok"` con el `issue`/`pull` intacto y `comments =
{state:<palabra>, total:0, truncated:false, items:[]}`.

Gate, `number` inválido, proyecto desconocido, `sin repo` y `sin remoto` no
invocan la consulta de comentarios: los casos que no pueden ser `ok` no gastan
un proceso. Por eso `sin gh` en comentarios sólo se puede cubrir por unitario: si
falta `gh`, el `gh view` del detalle también falla y `comments` es `null`.

### 5. Topes, saneado y `clean_body`

- Máximo 5 comentarios, los últimos en orden cronológico; si el nodo trae más,
  se queda con los últimos y `truncated` lo declara.
- El cuerpo pasa por `clean_body(raw, max)`, extraído de `issue_detail` y
  compartido: `\r\n`/`\r` → `\n`, controles salvo `\n` y `\t` → espacio, `trim`;
  vacío o sólo espacios → `body: null` y nunca truncado; si se corta,
  `bodyTruncated: true`. El cuerpo del issue sigue con tope 2000 y cada
  comentario con 1000.
- `author`: `login` sin controles, `trim`, ≤40; ausente, null o vacío → `null` y
  la UI muestra `ghost`.
- `minimized`: `isMinimized` booleano; ausente → `false`; `true` se muestra
  marcado (`· minimizado`).
- `url`: sólo `https://github.com/` y ≤512, el mismo `github_url` del resto.
- Sin fecha en los comentarios. HTML y Markdown del cuerpo viajan literales.

### 6. UI: bloque al final del modal, texto plano

`paintComments(container, comments, kind)` se llama al final de `paintIssue`
(debajo del cuerpo y sus notas) y de `paintPull` (debajo de los checks). Todo se
arma con `el()`/`textContent`, nunca `innerHTML`.

- Si `comments` falta o es `null`, no dibuja nada.
- `state != "ok"` → una línea `comentarios: <palabra>`, sin ítems.
- `items` vacío → `sin comentarios` (issue) o `sin comentarios de conversación`
  (PR).
- Con ítems: encabezado `comentarios (<n> de <total>)` y cada comentario en
  `div.receipt-check.comment` con el autor como enlace a GitHub
  (`target="_blank" rel="noopener noreferrer"`) sólo si la URL pasa el filtro de
  `github.com`, o como texto (`ghost` si es null); marcas ` · minimizado` y
  ` · recortado`; cuerpo en `p.issue-body` (`white-space: pre-wrap;
  overflow-wrap: anywhere`) o `sin texto`.
- Si `truncated`, nota `comentarios recortados; abrir en GitHub para ver más`.
- Sólo se agrega una regla CSS (`.comment .receipt-head a { color:
  var(--accent); }`); el wrap y el scroll a 390 ya los dan `.issue-body` y
  `.modal-box`.

## Alcance

- Un campo aditivo en dos reportes, una consulta GraphQL en paralelo, un bloque
  de UI en dos modales y un ejecutor más que se inyecta en los tests.
- Sin rutas, flags, `PROTOCOL`, daemon, layout/ratios ni `Cargo.toml` nuevos;
  `serve/mod.rs` sólo pasa `&github::run_gh` a los dos handlers.
- Fuera de alcance: paginar comentarios, mostrar fechas, reviews o comentarios
  inline de un PR, escribir o responder comentarios.

## Tests y verificación (Windows, 2026-12-15)

- `serve/github.rs` (unitarios): los reportes no `ok` llevan `comments: null`; la
  query pide `comments(last: 5)` sobre `issue` o `pullRequest` con `totalCount` y
  los nodos; `parse_comments` deja los últimos 5 en orden con `total` y
  `truncated`; `clean_body`, autor, `minimized`, URL y clasificación de errores.
- `serve`: el detalle de issue y el de PR lanzan `gh view` y una consulta de
  comentarios, y la segunda consulta sale de la caché; corren en paralelo con el
  mismo presupuesto restante; un fallo de comentarios conserva el detalle `ok`
  con la palabra del estado; `sin repo`/`sin remoto` no consultan comentarios.
- `home_ui`: el modal de issue pinta los comentarios como texto literal con
  autor, marcas y recorte; el vacío dice `sin comentarios` y el fallo
  `comentarios: <palabra>`; en PR el vacío dice `sin comentarios de
  conversación` y los ítems salen con el mismo formato.
- Prueba real con `gh`: `cli/cli#14090` → `total: 231`, 5 ítems,
  `truncated: true`, 747 ms; `cli/cli#15341` (PR) → `total: 4`, 4 ítems,
  `truncated: false`, dos cuerpos `bodyTruncated: true` y el primero
  `minimized: true`, 980 ms.
- `fmt`, clippy `-D warnings` y `build --release` en 0; `lib` 449/449; `serve`
  79/79; `home_ui` 60/60; `browser` 12/12; `layout_store` 7/7; `verify-all`
  160/160.

## Consecuencias

- Los dos modales muestran la conversación reciente sin salir de la home ni
  abrir GitHub.
- El detalle mantiene su presupuesto de 3 s: la consulta extra va en paralelo y
  la caché de 30 s cubre las dos llamadas.
- Un fallo de comentarios ya no hace perder el issue o el PR: la degradación es
  por bloque y visible en el modal.

## Límites

- **Últimos 5 comentarios.** No hay paginado; `total` y `truncated` dicen cuánto
  queda afuera. En un PR no entran reviews ni comentarios inline.
- **Los fallos de comentarios se cachean 30 s**, como todo fallo; no hay
  `refresh` en el detalle.
- **`scrollWidth` a 390 no está automatizado.** El harness no evalúa JS; el
  Tester lo midió por CDP: documento 390/390, modal 356/356, comentario 356/356,
  y las cajas scrollean con su contenido máximo (1234 px en issue, 1510 px en
  PR).
- **`sin gh` en comentarios sólo por unitario**: con `gh` ausente falla primero
  el detalle y `comments` es `null`.
- **El tabulador se conserva** en el cuerpo (`\t`); el resto de los controles
  pasa a espacio y los saltos se normalizan a `\n`.
- **Los tests usan el stub con dos marcadores**: `support::calls` (batch) ya no
  cuenta las líneas `comments(last:`; `comment_calls` las cuenta, y el reap de
  comentarios escribe `{log}.comments.after`.
