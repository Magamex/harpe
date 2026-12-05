# 0157 — Terminal web sobre el PTY (0.4a)

Fecha: 2026-12-05
Estado: implementado; verificado con 148/148

## Contexto

La fase 0.3 cerró el shell web de lectura: sesiones, flujo, diff, bandeja y
routing. El dueño pidió poder **trabajar** desde la página, no sólo mirar. 0.4a
abre la fase con la pieza que todo lo demás necesita: una terminal real en el
navegador, atada al PTY que el daemon ya mantiene.

El proyecto no tiene npm ni build de frontend y no usa CDN. La terminal se
resuelve con **xterm.js vendorizado** y un WebSocket contra el mismo protocolo
que usa el mux. No hay modelo, no hay nube y no se agrega un servicio.

## Decisión

1. **xterm.js 5.5.0 vendorizado.** Se embeben `xterm.js` (289.441 B),
   `xterm.css` (5.559 B), `addon-fit.js` 0.10.0 (1.497 B) y sus dos licencias
   MIT en `serve/assets/vendor/`, con `include_str!`. Un test con `sha2`
   (dev-dependency) compara los SHA-256: reemplazar un archivo rompe la suite.
   Alternativa descartada: render de texto server-side; pierde colores, cursor,
   pantalla alterna y scrollback, y 0.5 necesita una terminal de verdad.
2. **WebSocket `/ws/terminal?session=<id>`.** Auth antes del upgrade: cookie
   `harpe_session` **o** `?token=`; un `Origin` presente debe ser loopback en el
   puerto del server y uno ausente exige `?token=` (es un script). Sin token:
   `401` antes del upgrade. El guard HTTP genérico no corta esta ruta.
   - Límites: 4 conexiones, 2 por sesión, frames ≤64 KB, ping cada 30 s. La
     inactividad de 30 min cierra conexiones **muertas** (un pong cuenta como
     actividad), no una terminal sana sin tecleo.
   - Cierres: `1008` (`read-only`, `token`, `etiqueta ambigua`,
     `sin token del panel`), `1011 daemon`, `1000 cerrada`.
3. **Tokens de panel, resueltos por attach.** `harpe serve --panel-token
   <id|id8|label>=<token>` (repetible) valida sólo el formato al arrancar y
   resuelve contra `session.list` **en cada attach**, para que un panel delegado
   creado después del server funcione. Una etiqueta ambigua falla sólo el attach
   a esa etiqueta, no todos. Los tokens viven en memoria y nunca aparecen en
   `/api/state`, logs ni DOM.
4. **Entrada y resize opt-in, separados.** Sin `--allow-input` la terminal es de
   sólo lectura: muestra output y snapshot, deshabilita el teclado y avisa
   `reiniciá con --allow-input`; un `input` cierra con `1008 read-only`. El
   resize se acepta sólo con `--allow-resize`, porque cambia el PTY de **todos**
   los viewers (incluido el mux) y compite con su layout. Sin el flag, el fit es
   local al navegador y el PTY no cambia.
5. **Ciclo de vida.** Un WS = un `session.attach`; al cerrar se hace `detach` y
   la sesión sigue. Reconexión con backoff 1/2/5 s, `reset()` y snapshot nuevo.
   Dos pestañas por sesión comparten PTY y tamaño; el scrollback es local.
6. **CSP estricta.** No se relajó nada: `style-src 'self'` y `script-src 'self'`
   siguen igual. Verificado en un navegador real: xterm pinta con la CSP actual,
   así que el fallback pre-aprobado (`unsafe-inline` sólo en `/terminal`) **no se
   usó**.
7. **Página.** `/terminal?session=<id>` con xterm + fit, sidebar de sesiones,
   estado de conexión, `adjuntar`/`soltar`/`reconectar`, `foco al terminal` y
   `role="application"`; `aria-live` sólo en el estado. Sin JS: aviso y enlace a
   `/api/state`. El dashboard gana un enlace `abrir terminal` por fila.

## Verificación

- `fmt`, `clippy -D warnings` y `build --release` limpios.
- 4 tests de integración (`tests/serve_ws.rs`) con daemon real y cliente
  `tokio-tungstenite` (dev-dependency): snapshot + eco + resize, read-only
  cierra con `1008`, panel token, dos viewers con el mismo output.
- `serve` 11/11, `web` 12/12, lib 255/255; `verify-all` **148/148**.
- En el navegador de Orca, con `cmd.exe` real: xterm pinta con CSP estricta,
  `echo HOLA-DESDE-LA-WEB` vuelve por el WS, el resize con `--allow-resize`
  cambia el PTY de 120×50 a 83×38, y sin resize el texto pinta igual y el PTY
  queda en 120×50. Sin `--allow-input` aparece el banner de sólo lectura.
- La primera prueba encontró dos defectos que se corrigieron antes de cerrar:
  sin `--allow-resize` la terminal quedaba en blanco (el `fit` estaba atado al
  flag), y una etiqueta ambigua de `--panel-token` bloqueaba todos los attaches.
  También se hizo que query y cookie sean alternativas en la auth del WS.

## Límites

- Sólo `127.0.0.1`; sin TLS, sin `0.0.0.0`, sin multi-usuario.
- La entrada no filtra comandos: es una terminal. La protección es el flag, el
  token y el botón de soltar.
- Cuatro conexiones y dos por sesión; el scrollback del navegador es de 5.000
  líneas y no se persiste.
- El cierre por inactividad de 30 min sólo alcanza conexiones muertas; un
  navegador vivo responde pings y sigue abierto.
- No entran comandos guardados (0.4b), capas flotantes (0.4c), CDP, creación o
  cierre de sesiones ni escritura de archivos.
- El paquete de D2 ya no corresponde al binario; D1 debe reempaquetar.

La 0.4a deja **37 piezas** y **148 targets**.
