# 0192 — La cola de avisos en un módulo con dependencias inyectadas

Fecha: 2026-12-11
Estado: implementado; commiteado en `3c66873` + `9bc2f2a`

Base: `61d6743` (0.28.0).

## Contexto

La 0.27 sumó el contador en el título y los avisos de escritorio opt-in de la
bandeja: borde `age_ms === null`, `Set` de filas vistas, cola para las bloqueadas
por el cooldown de 10 s y revalidación al descargar la cola. Todo vivía dentro de
`home.js`, que ya pasaba de 1400 líneas y mezcla el DOM, el `localStorage` y el
poll de `/api/state`.

La cola estaba cubierta sólo por `scripts/e2e-avisos-0.27.mjs`, un E2E manual
que levanta Chrome, `serve` y `Browser.grantPermissions`. Es el contrato
completo, pero es caro y no corre en CI; su caso de apagar los avisos los deja
apagados y espera 13 s, así que no mira el apagado y re-encendido. Ese hueco
dejaba un defecto: el toggle apagaba los avisos sin vaciar la cola, y si se
volvía a encender antes del próximo poll, lo pendiente sonaba. El caso `b2` del
harness nuevo lo delata: con un `clearPending` vacío da 2 avisos y con el real,
1.

## Decisión

1. **Módulo con dependencias inyectadas.** `createAvisos({ now, notify, setTitle,
   getEnabled })` devuelve `{ update, clearPending }`. El módulo no toca el DOM,
   `window`, `localStorage` ni el permiso: sólo el `Set` de vistas, el `Map` de
   pendientes, el cooldown y la poda de lo que salió de la bandeja. La página
   inyecta `Date.now`, un `showNotice` que devuelve si funcionó, el `setTitle`
   del contador y `canNotify` (switch + API + permiso).
2. **Servido como `/avisos.js`, bytes de disco.** `assets/avisos.js` se incluye
   con `include_str!` y `serve` lo expone en `/avisos.js` con la misma CSP
   (`script-src 'self'`). Un test de `--test serve` compara la respuesta con el
   archivo en disco: lo que prueba Node es exactamente lo que ejecuta el
   navegador. El guard de mojibake cubre el archivo y su punto medio.
3. **Harness de Node, no un navegador headless.** Un Edge/CDP headless no tiene
   dónde mostrar el toast, el permiso depende del perfil y el cooldown pediría
   esperas reales o un reloj falso inyectado por CDP: más frágil y más lento que
   el mismo módulo bajo Node con un reloj y un `Notification` falsos. `require`
   funciona porque el módulo exporta `module.exports` cuando no hay `window`; el
   harness corre con `node`, sin perfil, sin CDP y sin permisos.
4. **Qué cubre.** Dos bloqueos dentro del cooldown (el segundo espera y suena
   después de los 10 s); switch apagado antes del flush (no suena); apagado y
   re-encendido (la cola quedó vacía por el toggle); fila acusada antes del flush
   (no suena); fila que sale y vuelve (reavisa). Cinco casos, ocho líneas `OK`.
5. **Qué no cubre.** El toast del sistema operativo, el permiso del navegador y
   la llamada del toggle en la página (`home.js` pasa `avisos.clearPending()` al
   apagar). Eso sigue en la verificación con navegador y permiso concedido.

## Dónde corre

- `scripts/check.ps1` corre `node scripts/avisos-queue.mjs` entre clippy y el
  build release, vía un `Invoke-Node` que relaja `$ErrorActionPreference` igual
  que `Invoke-Cargo` (los warnings de Node también van a stderr). Necesita `node`
  en el PATH.
- El job `verify` de `.github/workflows/ci.yml` lo corre en los tres runners
  (`windows-latest`, `macos-15-intel`, `ubuntu-latest`), después de
  `cargo test --workspace` y antes del build release.
- `verify-all` sigue contando sólo targets de `cargo test`: el harness es un
  script de Node, no un target de Rust, y meterlo ahí inflaría la cuenta con algo
  que no es cargo. Sus 5 casos se reportan aparte. `verify-all` queda en 159.

## Consecuencias

- Los avisos se pueden probar sin navegador y sin permisos, en Windows, macOS y
  Linux, con el mismo código que sirve la página.
- El toggle ahora vacía la cola: apagar gana sobre lo encolado, aunque no haya un
  poll en el medio.
- `home.js` se queda con el DOM, el permiso, el `localStorage` y la pintura; la
  lógica de la cola tiene un solo dueño.
- Agregar un asset de la home implica tocar el `include_str!`, la ruta del
  router, el test de assets y el guard de mojibake; el módulo nuevo ya está en
  los cuatro.

## Límites

- **El harness no es el navegador.** Un fallo en el cableado de `home.js`
  (inyectar mal `now` o `notify`, o no llamar a `update`) no lo ve Node; lo ve la
  verificación manual con permiso concedido.
- **Sin toast real.** Que el sistema operativo muestre la notificación, y que el
  permiso se pueda revocar con la página abierta, sigue siendo manual.
- **El reloj es falso, no acelerado.** Los 10 s del cooldown se simulan, no se
  esperan: no mide deriva del reloj real.
- **Nada de `clearPending` fuera del toggle.** Si otro camino apagara los avisos,
  tendría que llamarlo también; hoy el único es `toggleNotify`.
