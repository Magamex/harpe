# 0164 — Evidencia web en el cockpit

Fecha: 2026-12-05. Repo `b47e73c`, 154 targets. Sin flags nuevos, sin POST,
sin ejecutar checks desde la web.

## `e`

La fila de detalle suma una línea después del flujo, sólo si el perfil efectivo
mantiene la revisión (`review_required`). El candidato del panel sale de su
`ReviewRow`; la evidencia se busca por coincidencia exacta y se toma la más
nueva:

- coincide: `browser: ok · 1280x800 · hace 3m · Login` (o `fallo`).
- hay evidencia de otro candidato: `browser: sin evidencia para este candidato`.
- no hay evidencia: `browser: sin evidencia`.
- un panel sin candidato nunca inventa un match.
- si el perfil apaga review/evidencia, la línea no se agrega.

Los anchos 60/62/76 se respetan con el mismo recorte de una línea que el resto
del detalle. `e` sólo lee `.harpe/evidence/browser/*.json`; no lanza nada.

## `/browser` y `/api/browser`

- `GET /browser`: página de sólo lectura con token, CSP estricta, CSS/JS
  externos. Lista más nueva primero: fecha, host, `ok`/`fallo`, candidato id8,
  `vigente`/`stale`, JSON y PNG. Sin evidencia: `sin evidencia de browser`.
- `GET /api/browser`: `{ evidence: [{ file, at, host, title, viewport, ok,
  candidate, stale, screenshot, problems }], warnings }`. `screenshot` y
  `file` son nombres, no rutas. Nunca incluye consola/red completas ni el
  contenido de los archivos. Un JSON roto se omite y queda en `warnings` y en
  stderr.
- `GET /evidence/browser/<archivo>`: sólo
  `<yyyymmdd-hhmmss>-<id8>.json|png`; canonicaliza con
  `harpe_guard::require_safe`, rechaza symlinks y devuelve 404 para cualquier
  otra cosa. `Content-Type` correcto y `Cache-Control: no-store`.
- La web no acepta URLs, no lanza checks, no escribe evidencia y no tiene POST.

## Skill

La skill builtin menciona `browser check --url <http(s)> --expect-selector
<css> --json` y la ruta `.harpe/evidence/browser/`.

## Límites

- Sin `--allow-browser`, sin `/browser` que ejecute, sin multi-pestaña, sin
  diff visual y sin red externa desde la web.
- Los JSON de evidencia pueden contener mensajes de consola de la página; no
  contienen cookies, cabeceras ni cuerpos.
- El motor de check/list no cambia en 0.6b.

La 0.6b deja **44 piezas** y **155 targets**.
