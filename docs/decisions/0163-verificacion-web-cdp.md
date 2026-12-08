# 0163 — Verificación web con CDP

Fecha: 2026-12-05. Repo `7d93430`, 153 targets. Sin red en runtime salvo la
página que se pide verificar. Sin dependencias nuevas de terceros.

## Contexto

La 0.6a agrega `harpe browser check`: un Edge/Chrome headless por check, CDP
mínimo y evidencia local. No hay web, POST, cockpit ni skill todavía; eso es
0.6b. El motor no conoce el daemon ni `serve`.

## Motor

- Descubrimiento: `HARPE_BROWSER` → Edge en Program Files → Chrome en Program
  Files (x86/x64) → `msedge`/`chrome`/`google-chrome`/`chromium` en PATH. Sin
  navegador: `navegador no encontrado`, exit 2. La 0171 ajusta el orden final:
  `google-chrome` antes que `chromium` para no elegir el snap roto de Ubuntu.
- Un navegador por check, perfil temporal `%TEMP%/harpe-cdp-<uuid>`, sin
  `--no-sandbox`, sin reuso entre checks. Se mata el árbol (`taskkill /F /T`
  en Windows; grupo propio y `kill(-pid)` en Unix, ver 0171) en éxito, error,
  Ctrl+C y timeout; el perfil se borra
  best-effort con reintentos (50/100/200/400/800/1600 ms), limpiando el
  atributo de solo lectura sin shell. `HARPE_PROFILE_ROOT` permite a los tests
  usar una raíz propia y comprobar que queda vacía.
- `DevToolsActivePort` se lee con poll de 50 ms y tope de 10 s. El page target
  sale de `GET /json/list`; el cliente WS usa ids, router de respuestas/eventos
  y timeouts (`tokio-tungstenite`, ya en el lock).

## Contrato

```
harpe browser check --url <http(s)> [--wait-selector <css>]... [--wait-text <t>]...
  [--expect-selector <css>]... [--expect-text <t>]... [--status <n>]
  [--viewport 1280x800] [--screenshot] [--candidate <sha>] [--dir .harpe]
  [--timeout 30] [--ignore-console] [--allow-http] [--json]
harpe browser list [--dir .harpe] [--json]
```

- Sólo `http`/`https`. `http` fuera de loopback exige `--allow-http`.
  `file:`, `data:`, `javascript:`, `about:`, `ftp:` y credenciales en la URL se
  rechazan con exit 2.
- Veredicto `ok`: documento cargado, sin excepción, sin `console.error` (salvo
  `--ignore-console`), sin request fallido (`net::ERR_ABORTED` no cuenta), sin
  respuesta ≥400, todas las expectativas y `--status` si se pidió. Warnings y
  `Log.entryAdded` se guardan pero no fallan. El 404 de `/favicon.ico` es ruido
  del navegador: se guarda en `network` pero no afecta `ok` ni `problems`; otros
  recursos 404 sí fallan.
- Exit 0 ok, 1 check fallido, 2 no verificable (sin navegador, arranque,
  timeout de infraestructura, URL/argumentos inválidos).

## Evidencia

`.harpe/evidence/browser/<yyyymmdd-hhmmss>-<id8>.json` (+ `.png`), schema
`harpe-evidence-browser/v1`:

```json
{
  "schema": "harpe-evidence-browser/v1",
  "at": "2026-12-05T14:03:11Z",
  "url": "http://127.0.0.1:8080/",
  "final_url": "http://127.0.0.1:8080/login",
  "title": "Login",
  "viewport": { "w": 1280, "h": 800 },
  "browser": { "name": "msedge", "version": "140.0" },
  "candidate": "8f2a…",
  "stale": false,
  "ok": true,
  "duration_ms": 1840,
  "checks": [{ "kind": "selector", "value": "#form", "ok": true }],
  "console": [{ "type": "error", "text": "…" }],
  "network": [{ "method": "GET", "status": 404, "host": "127.0.0.1", "path": "/favicon.ico" }],
  "screenshot": "…png",
  "ignored_console": false,
  "problems": []
}
```

- Topes: JSON ≤64 KB, console/network ≤50 entradas, textos ≤200, PNG ≤2 MB (si
  excede no se guarda y se anota).
- Nunca cookies, cabeceras, cuerpos, query ni fragmentos. La red guarda método,
  status, host y path; `data:` se reduce a su esquema.
- Escritura atómica con `require_safe` sobre el proyecto y `tmp`+`rename`, sin
  backup. No se borra evidencia vieja.
- `--candidate` compara con el candidato actual (`candidate_paths` +
  `hash_paths`); si difiere o no hay candidato, `stale:true` y aviso a stderr.

## Límites

- No hay web/POST, `/browser`, cockpit, skill, multi-pestaña, auth, descargas,
  vídeo, diff visual ni Playwright. 0.6b los agrega como lectura.
- No se promete E2E completo ni móvil real; sólo viewport.
- Un comando mal escrito no aplica: la URL es explícita y la página corre con
  el sandbox del navegador.

La 0.6a deja **43 piezas** y **154 targets**.
