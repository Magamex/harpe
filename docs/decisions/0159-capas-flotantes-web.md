# 0159 — Capas flotantes en la web (0.4c)

Fecha: 2026-12-05
Estado: implementado; verificado con 150/150

## Contexto

La fase 0.4 ya tenía terminal web (0.4a) y comandos guardados (0.4b). Faltaba la
idea que el dueño trajo de **Rex**: una ventana con una capa en mosaico y **capas
flotantes** encima, con posición, tamaño, orden y minimizar. 0.4c la implementa
**sólo en la web** y cierra la fase.

No se toca el layout del mux, no se escribe ningún archivo y no se agrega una
segunda verdad de workspaces: `/workspace` es una disposición del navegador.

## Decisión

1. **Página `/workspace`.** Una terminal **base** a pantalla completa y capas
   flotantes encima (hasta 6). La base es la sesión de `?session=` si viene, si
   no la base guardada, si no la primera; si la pedida no existe se usa la
   primera con un aviso. `/terminal` no cambia y ambas páginas se enlazan.
   - No hay pestañas por workspace del mux: el layout del mux se lee para el
     orden de sesiones, no se replica ni se edita.
   - `nueva capa` elige una sesión libre; **no se permiten dos capas con la misma
     sesión**, pero la base sí puede repetirse una vez (sirve para mirar
     scrollback en una y escribir en otra). El selector excluye las sesiones ya
     usadas por otras capas y revierte un cambio inválido.
2. **Persistencia en `localStorage["harpe.workspace.v1"]`**, schema
   `harpe-web-layout/v1` (`base`, `layers[{session,bounds,z,min}]`, `focus`,
   `saved_at`). Es una disposición **de este navegador**: no viaja entre equipos
   ni navegadores y se dice. El archivo `.harpe/web-layout.json` queda para una
   pieza posterior si el dueño lo pide.
   - Guardado con debounce de 250 ms y sólo en eventos (fin de drag/resize,
     minimizar, cerrar, apilar, enfocar, cambiar base o sesión).
   - Al restaurar se valida el schema, se clampean bounds (mínimo 0.2, dentro de
     0..1), se descartan capas mal formadas y se **omiten** las sesiones que ya
     no están con un aviso, sin borrar la entrada: si la sesión vuelve, la capa
     reaparece. El zoom no se persiste.
3. **Geometría y apilado.** Bounds en fracciones de 0..1 (el resize del navegador
   no recalcula nada), drag con `setPointerCapture` en el encabezado y resize por
   asa; `z` entero monótono y foco al frente; subir/bajar intercambian con el
   vecino; minimizar deja una pestaña en la barra inferior y restaurar vuelve a
   los bounds; zoom ocupa el lienzo y se sale con `Esc` o el botón.
   - Teclado: flechas 1 %, `Shift` 5 %, `Alt+flechas` redimensiona; botones con
     `aria-label` completo.
   - `role="group"` con `aria-label`, no `dialog`: no es modal, no atrapa el foco
     y conviven varias.
   - Drag y resize ajustan el xterm **localmente** durante el movimiento; el
     `resize` al PTY se manda una sola vez al soltar (o una por tecla). Sin
     `--allow-resize` el PTY no cambia y el texto puede cortarse distinto.
4. **Límites de conexión.** El tope sube a **8 conexiones totales y 2 por
   sesión** (antes 4/2), porque base + capas + otra pestaña no entraban. Sin
   cupo, la capa queda en `sin conexión` con el motivo y `reintentar`; no se
   rompe la disposición ni se reintenta en bucle. Sin `--allow-input`, la base y
   todas las capas son de sólo lectura con banner.
5. **Comandos guardados a la capa enfocada.** El encabezado dice
   `comandos → <label>`; el formulario mantiene la confirmación en dos pasos y el
   render del servidor. El poll de sesiones **no** borra un formulario abierto:
   sólo re-renderiza cuando cambia la firma del contexto (capa, permisos, lista o
   error) y nunca toca el formulario de la capa enfocada.
6. **Cliente WebSocket compartido.** `terminal-core.js` concentra xterm,
   conexión, snapshot/reset, backoff y frames; lo usan `/terminal` y
   `/workspace`. No hay dos copias de la reconexión y `/terminal` conserva su
   comportamiento.
7. **CSP de `/workspace`.** Es la única ruta con
   `style-src 'self' 'unsafe-inline'`: la geometría de las capas se aplica con
   `element.style` y algunos motores la bloquean con `style-src 'self'`.
   `script-src` sigue `'self'` sin `unsafe-*`, `img-src`/`connect-src` no cambian
   y el HTML lo genera nuestro JS con `textContent`; `/`, `/terminal` y todos los
   assets conservan la CSP estricta. Es una excepción de una ruta, no del
   producto.

8. **Móvil (≤720 px).** Las capas dejan de flotar: se ve una hoja a la vez con un
   selector `capas`, sin drag/resize; la base queda de fondo. Es más honesto que
   ventanas flotantes de 100 px.

## Verificación

- `fmt`, `clippy -D warnings` y `build --release` limpios; `node --check` de los
  tres JS.
- 4 tests de `workspace` (token, `/workspace` con
  `style-src 'self' 'unsafe-inline'` y `/` y `/terminal` estrictas, assets sin
  externos ni `eval`, schema, topes 8/2), 7 de `serve_ws` (incluye la 3.ª
  conexión a una sesión), `serve` 11/11, `web` 12/12, `commands` 10/10, lib
  258/258.
- `target/verify-all.ps1`: **150/150**.
- En el navegador de Orca, con `cmd.exe` reales: base con `?session=`, dos capas
  con terminales, drag y guardado, minimizar/restaurar, zoom/`Esc`, recarga con
  las capas en su sitio, selector sin duplicados y etiquetas `cmd.exe · id8`,
  móvil 390 con hoja y selector, sin `--allow-input` con banner y comandos
  deshabilitados, y comandos ejecutados en la capa enfocada (`HOLA-LAYER`).
- La revisión encontró y corrigió antes de cerrar: el arranque restauraba capas
  antes del primer `/api/state` (no aparecían al recargar), `?session=` perdía
  contra la base guardada, el drag mandaba un resize al PTY por píxel, restaurar
  una capa minimizada no reajustaba el terminal, los duplicados de sesión se
  deduplicaban al recargar, el poll borraba el formulario de comandos y el
  `pointerdown` de la cabecera capturaba el puntero y dejaba sin efecto a los
  botones (`minimizar`, `zoom`, `subir`/`bajar`, `cerrar`) y al selector de
  sesión; ahora el drag ignora los controles interactivos.

## Límites

- No hay runner de JS: la geometría, el z-order, el drag/resize y la restauración
  se verifican a mano; los tests cubren sintaxis y la revisión estática de los
  assets.
- La disposición es por navegador (localStorage), no por proyecto; no viaja entre
  equipos.
- 6 capas y 8 conexiones; sin snapping, sin pestañas nuevas, sin grupos y sin
  editar el layout del mux.
- El terminal sigue sin ser accesible con lector de pantalla; está dicho en la
  ayuda.
- No entran CDP/navegador, remoto, TLS, crear/cerrar sesiones ni archivos
  `.harpe`.
- El paquete de D2 sigue desactualizado; D1 debe reempaquetar.

La 0.4c deja **39 piezas** y **150 targets**; con ella cierra la fase 0.4.
