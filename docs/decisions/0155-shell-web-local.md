# 0155 — Shell web local (`harpe serve`)

Fecha: 2026-12-04
Estado: implementado; verificado con 146/146

## Contexto

La 0.2.0 cerró el ciclo ODD/RDD en la TUI: flujo, tareas, recibos, RDD por
panel, proveedores declarados y routing por rol. Faltaba **superficie**. El
dueño eligió, sobre la propuesta de `docs/roadmap-1.0.md`, una **UI web local
servida por el binario Rust**: el motor no se reescribe y la capa de dibujo es
un HTML/CSS/JS embebido, sin Node, sin build, sin CDN. Tauri queda como
envoltorio posterior.

Este slice abre la fase 0.3 con la pieza más barata y verificable: **sólo
lectura**. Muestra sesiones, estado y paso de workflow; no tiene terminal,
navegador, diff ni escritura.

## Decisión

1. **`axum` como dependencia nueva.** Es la primera dependencia que el proyecto
   agrega fuera de la familia que ya usaba (`tokio`, `serde`, `uuid`). Se
   justifica porque 0.4 necesita un WebSocket al PTY y 0.5 un cliente CDP:
   `tiny_http` es bloqueante y sin WS, y un servidor HTTP a mano es reescribir
   `hyper` con errores propios. Entra con `default-features = false` y sólo
   `http1` + `tokio`; el árbol es MIT/Apache-2.0 y de la misma familia que
   `tokio`.
2. **Bind fijo a `127.0.0.1` y puerto efímero.** `--port 0` elige un puerto
   libre y el binario imprime **una línea** con la URL real
   `http://127.0.0.1:<puerto>/?t=<token>`. `--token` permite fijarlo para tests
   y scripts; vacío es error de arranque. Sin `--token`, UUID v4 por corrida.
   `0.0.0.0`, TLS y servicio quedan fuera.
3. **Token en la URL, cookie después.** El primer `GET /?t=<token>` válido
   responde `302 /` y `Set-Cookie: harpe_session=<token>; HttpOnly;
   SameSite=Strict; Path=/`, para sacar el token de la barra. El token de la
   URL **gana siempre**, aunque haya una cookie o un `Authorization` viejos:
   las cookies no están separadas por puerto y, sin esto, reiniciar `serve`
   dejaba al usuario afuera hasta borrarla. Los scripts usan
   `Authorization: Bearer`. Sin token o con token incorrecto: `401` sin HTML.
   Comparación en tiempo constante, sin dependencia.
4. **Sólo GET y HEAD; rutas fijas.** `/`, `/app.css`, `/app.js`, `/api/state`,
   `/api/health` y `/favicon.ico` (204); el resto `404` JSON y otro método
   `405`. `Origin`, si viene, debe ser `http://127.0.0.1:<puerto>` o
   `http://localhost:<puerto>`; ausente se acepta con token. Sin CORS,
   `Referrer-Policy: no-referrer`, `X-Content-Type-Options: nosniff`,
   `Cache-Control: no-store` en `/api/*` y CSP sin `unsafe-inline`. No hay
   filesystem dinámico que atravesar: los assets están embebidos.
5. **`/api/state` (`harpe-web/v1`).** Devuelve `200` aunque el daemon no
   responda, con `daemon.ok:false` y un error acotado; la página no se cae.
   - `workspaces[].tabs[].sessions[]` o `loose[]`: `id`, `id8`, `label`
     (basename/alfanumérico, nunca la ruta), `alive`, `state`,
     `needs_decision`, `delegated`, `resources` y `flow`.
   - `flow` usa el binding de O3: perfil por panel, candidato por repo con
     `PanelReview` (caché 5 s), recibo del candidato y acuse del `.harpe` del
     proyecto. La web no dice `listo` sin acuse mientras la TUI sí lo exige.
   - Layout: si `.harpe/mux-layout.json` carga, agrupa por workspace/tab con
     `retain_live` **en memoria**; lo que no está o no vive va a `loose`. Sin
     layout, todo va a `loose` y no se escribe nada.
   - Topes de 50 sesiones y 128 KB con `truncated:true`; `pending` cuenta
     `needs_decision`.
   - Fuera: snapshot, última línea, diff, comandos, worktree, repo, proveedor y
     routing. Esos datos no salen del proceso.
6. **Página embebida, sin build.** HTML, CSS y JS separados con `include_str!`
   para que la CSP no necesite `unsafe-inline`; polling cada 1500 ms; tabla
   `estado · panel · flujo · siguiente · ack`, contador de pendientes, banda
   `daemon no responde` sin borrar el último estado bueno, tarjetas por debajo
   de 720 px y `<noscript>` que remite a `/api/state`.
7. **Proceso.** El servidor bloquea hasta Ctrl+C, no crea daemon ni escribe. Si
   el daemon no está, la página carga igual y se actualiza cuando aparece.
   `--open` es opt-in: un servidor no abre ventanas sin que se lo pidan.
8. **Un slice, no dos.** Separar API y página habría publicado un JSON sin
   interfaz, que no valida la decisión de dependencias ni el criterio de la
   fase. **0.3b** (target 147) suma diff resumido, bandeja detallada,
   proveedor/routing y pulido visual; recién ahí la fase 0.3 está completa.

## Verificación

- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
  -D warnings` y `cargo build --release --workspace` limpios.
- `crates/harpe-tui/tests/serve.rs` (target nuevo) con 6 casos: daemon real +
  `serve` hijo, URL impresa, `/api/state` 200 y JSON válido, `401` sin token,
  `405`, `Origin` ajeno `403`, HEAD sin cuerpo, cookie + `302`, cookie vieja con
  token nuevo, `--token ""` con error, repo sin cambios y puerto liberado.
- 11 unitarios en `serve` (token, métodos, `Origin`, JSON con y sin daemon,
  flujo con acuse, layout, cabeceras, assets).
- `target/verify-all.ps1`: **146/146**.
- Revisión visual a ojo: 1280/1920 y 390 px, sin JS y sin daemon.

## Consecuencias

- La capa web no reescribe el motor: `harpe serve` es otro cliente de control,
  igual que el mux, y el daemon no cambia.
- El token queda en el historial del primer GET; se mitiga con el `302`,
  `no-referrer` y la ausencia de recursos externos. `--token` es para
  tests/scripts, no para uso diario.
- La fase 0.3 sigue abierta: diff, bandeja y proveedor/routing no entran acá.
  0.4 (terminal web + snippets) y 0.5 (navegador/CDP) tienen la base HTTP que
  necesitan.
- No hay publicación, instalador, firma ni remoto: D1 sigue bloqueado por
  remote + `gh auth`. El paquete de D2 es anterior a esta pieza (incluye el
  binario 0.2.0 sin `serve`): D1 debe volver a empaquetar con el árbol final.

La 0.3a deja **35 piezas** y **146 targets**.
