# 0203 — Fixtures, esperas y harness determinista

Fecha: 2026-12-15
Estado: implementado; commiteado en `c2a166d` (harness y tests) + `7a1474c` (fixtures y esperas)

Base: `92c5c77` (0.40.0).

## Contexto

La suite de `home_ui` y el test de paralelismo de comentarios tenían flakes que
obligaban a repetir corridas en CI:

- El test del candidato de freeze escribía `OTRO.md` después de capturar el
  candidato y guardar su recibo; pasados los 5 s de la caché de review, la home
  recalculaba otro candidato y la bandeja perdía la fila esperada (en Windows con
  Edge lento el `browser check` esperaba 2×60 s y fallaba).
- El test de cerrar el issue calculaba el centro de `#issue-close` con el modal
  en «cargando…»; si `paintIssue` pintaba el cuerpo entre el cálculo y el clic, el
  botón se corría y el clic caía en el cuerpo.
- El test de paralelismo de comentarios usaba sleeps (`1500 + 1500 ms`) para
  inferir concurrencia: pasaba por tiempos, no por un hecho comprobable.

Y no había forma de clicar el overlay de un modal sin depender de un selector o
de coordenadas calculadas a mano en el test.

## Decisión

### 1. Fixture de freeze y la caché de 5 s de review

`PanelReview::current` (`review.rs`) cachea el candidato 5 s. El test escribía
`OTRO.md` después de capturar el candidato (C1) y su recibo: vencida la caché, la
home recalculaba C2 y `for_candidate(C2)` no encontraba recibo, así que la regla
`evidence-missing` reemplazaba a `ack-required` y la fila de bandeja desaparecía.
Eso es comportamiento correcto del producto (un recibo viejo es evidencia stale),
no un bug, y no se cambió.

Criterio para fixtures que miran la bandeja:

- No escribir un archivo que cambie el candidato después de leerlo. El test manda
  `candidate: "e".repeat(64)` en `post_freeze` y verifica el 409 con
  `el candidato cambió: recargá y congelá de nuevo`, sin tocar el repo.
- Antes del `browser check`, un pre-assert rápido sobre `/api/state`: tiene que
  haber una fila de `inbox` con motivo `acuse`. Un fixture roto falla en
  milisegundos en vez de agotar dos esperas de 60 s.

### 2. Clic sobre un modal que crece

Cuando un botón cambia de lugar al llegar un fetch (el modal pasa de «cargando…»
al contenido), hay que esperar el contenido pintado con `--wait-after-selector`
antes de `--click-after`. En el test del issue se espera
`#issue-body p.issue-body` antes de `#issue-close`. No se toca `click_point` ni
el CSS: el harness no adivina layouts; el test dice cuándo está listo.

### 3. Paralelo determinista con `HARPE_GH_BARRIER`

El stub de `gh` (`tests/support/mod.rs`) gana un handshake opcional: cuando la
variable `HARPE_GH_BARRIER` está presente, el rol `view` y el rol `comments`
escriben su marcador (`{base}.view`/`{base}.comments`) y esperan el del otro
(2500 ms; si vence, el proceso sale con código 97 sin stdout). La variable la
ponen los tests de `github_comments_harness`; sin ella el stub queda inerte.

- El test de paralelismo baja los sleeps a 0: dos llamadas concurrentes pasan el
  handshake y devuelven `ok`; una ejecución serie hace que el primer proceso no
  vea a su par y salga con 97, así que falla de forma determinista.
- El unitario de `report_runs_view_and_comments_in_parallel_with_the_same_budget`
  afirma además que la espera restante es la misma para view y comments y que
  los `ThreadId` son distintos en PR **e** issue.
- El handshake quedó activo en todos los tests de `github_comments_harness`
  (detalle, caché, timeout, degradación), no sólo en el de paralelismo: 18/18 en
  3 pasadas, sin falsos fallos.

`HARPE_GH_BARRIER` es interno de tests y no se documenta en el README de usuario.

### 4. `--click-at <x,y>`

El harness gana un flag repetible para clics con puntero real en coordenadas del
viewport:

- Parseo estricto (`parse_click_at`): dos números finitos ≥0 separados por coma,
  con espacios tolerados; cualquier otra cosa (`abc`, `-1,2`, `1,2,3`, `NaN,3`,
  `4,inf`) sale con código 2 y `click-at inválido: …`.
- Orden: `clicks → presses → waits_after → clicks_after → click-at → wait-ms →
  expect`.
- Evidencia aditiva: `{kind:"click-at", value:"x,y", ok}`; si el clic falla, el
  problema `click-at: no se pudo pulsar x,y` sin abortar el resto.
- Uso en `home_ui`: el clic afuera de los modales de issue y PR se automatiza con
  `--click-at 4,4` a 1280×800; con la caja de 900 px centrada, `(4,4)` cae en el
  overlay (`.modal` fijo a pantalla completa, fuera de `.modal-box`). Los tests de
  comentarios que hacían `--click-after .comment` pasaron a
  `--wait-after-selector` para no clicar contenido que podía caer en un enlace.

## Alcance

- Harness de `browser check` (flag y fila `click-at`), stub de `gh` (handshake
  opcional) y tests de `home_ui`, `serve`, `browser` y `github`.
- Sin cambios en producto web ni servidor (`home.js`, CSS y `serve/` no se
  tocaron); sin dependencias nuevas ni cambios en `PROTOCOL`, `Cargo.toml` o
  `verify-all`.
- Fuera de alcance y como observaciones Bajas: aislar `HARPE_GH_BARRIER` sólo al
  test de paralelismo, y mover el bloque de inválidos de `--click-at` fuera de
  `skip_without_browser` para correrlo sin navegador.

## Tests y verificación (Windows, 2026-12-15)

- AC-1 `home_bandeja_keeps_the_row_when_the_freeze_candidate_changed`: 3/3
  (~5,5 s); sin `OTRO.md`, 409 con candidato falso y pre-assert de `acuse` en
  `/api/state`.
- AC-2 `home_opens_the_issue_detail_and_closes_with_escape`: 3/3 (~27–32 s); el
  cierre espera el cuerpo pintado antes del clic.
- AC-3 unitario de paralelo: misma espera restante y `ThreadId` distinto en PR e
  issue.
- AC-4 `github_comments_run_in_parallel_with_the_detail`: 3/3 (~1,9 s) con
  sleeps a 0 y handshake; los tests de detalle/caché/timeout/degrade con barrera,
  18/18 en 3 pasadas.
- AC-5 `click_at_clicks_at_coordinates_and_rejects_bad_values`: clic real en
  `/at` (fila `click-at`, `click 50,60`), e inválidos con código 2 y mensaje.
- AC-6: clic afuera real en los modales de issue y PR (`--click-at 4,4` a
  1280×800) los deja ocultos.
- AC-7: los tests de comentarios usan `--wait-after-selector` en vez de
  `--click-after` sobre `.comment`.
- `fmt`, clippy `-D warnings` y `build --release` en 0; `lib` 450/450; `serve`
  79/79; `home_ui` 60/60; `browser` 13/13; `layout_store` 7/7; `verify-all`
  160/160. Handshake a mano: view solo → 97 en ~3,1 s; comments solo → 97 en
  ~2,5 s; ambos → `ok` con dos líneas separadas en el log.

## Consecuencias

- Los flakes de `home_ui` dejan de depender de la velocidad de Edge o de Ubuntu:
  el fixture no se vence y el clic espera el contenido.
- El paralelismo se prueba por un hecho (ambos roles se encuentran) y no por una
  diferencia de tiempos.
- El harness puede clicar coordenadas reales, lo que permite automatizar
  overlays y puntos sin selector con evidencia propia.

## Límites

- **`HARPE_GH_BARRIER` está activo en todos los tests de `github_comments_harness`**,
  no sólo en el de paralelismo; aislarlo quedó como observación Baja.
- **Los inválidos de `--click-at` se testean con navegador disponible** (el bloque
  está dentro de `skip_without_browser`); moverlo quedó como observación Baja.
- **`--click-at` no espera un elemento**: es un clic real en el píxel `(x,y)`;
  para contenido que aparece tras un fetch, primero una espera (`--wait-after-*`).
- **Un clic en coordenadas depende del viewport**: los tests fijan `1280×800`
  cuando asumen que `(4,4)` cae en el overlay.
- **Sin cambios de producto**: un recibo viejo sigue dando evidencia stale
  (`evidence-missing`, sin fila); el fixture se adaptó al comportamiento, no al
  revés.
- **`verify-all` sigue en 160 targets y `home_ui` en 60 tests**; `lib` suma el
  unitario de `parse_click_at` (450) y `browser` el test real de `--click-at`
  (13). Lo que cambió en los tests existentes es que son deterministas.
