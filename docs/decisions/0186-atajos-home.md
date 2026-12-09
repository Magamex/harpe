# 0186 — Atajos de teclado en la home

Fecha: 2026-12-09
Estado: propuesta (diseño; sin implementar)

## Contexto

La home (0177–0185) se opera entera con mouse: árbol, sesiones, hasta tres terminales, bandeja, tareas, RDD y estado git. El objetivo es que se maneje como un cockpit, sin romper el terminal: xterm se queda con las teclas cuando el cursor está dentro.

Tres hechos del código mandan sobre el diseño:

- **El terminal es un `textarea` de xterm** (`.xterm-helper-textarea`), dentro de `#term`. `terminal-core.js` no escucha teclas: las recibe xterm y las manda por el WebSocket. Con `--allow-input` apagado el textarea queda `readonly`, `tabIndex=-1` y desenfocado (`setReadOnly`), así que ahí no hay PTY que proteger.
- **La home no tiene manejador global de teclado**: sólo un `keydown` en `document` para `Escape` (cierra el visor de archivo o el menú de creación). Todo lo demás son `click`.
- **La TUI tiene su mapa, y hay que respetarlo**: `Prefijo+c` crea tab, `Prefijo+x` cierra tab, `Prefijo+r`/`R` renombran, `Prefijo+?` abre ayuda, `Prefijo+1..9` enfoca panel, y dentro de los overlays (diff, flujo, bandeja, capacidades, fan) `r` refresca y `q`/`Esc` cierra (`crates/harpe-tui/src/mux.rs`, `mux_run.rs`). El dueño usa las dos superficies.

Un límite de verificación que hay que decir antes: `harpe browser check` **no sabe pulsar teclas ni hacer clic**. Sólo `--wait-selector`, `--wait-text`, `--expect-selector`, `--expect-text` y `--viewport`; las esperas son expresiones leídas, nunca scripts inyectados. Sin agregar entrada real, el contrato de UI con teclado no se puede automatizar.

## Decisión

### 1. Mapa: espejar la TUI, no inventar un mapa paralelo

El mapa propuesto (`n`, `c`, `b`, `r`) invierte dos teclas de la TUI: ahí `c` **crea** y `x` **cierra**, y `n` es «siguiente panel». Con `c` = cerrar en la web y `c` = crear en la TUI, el mismo dedo hace cosas opuestas según la superficie. Se corrige:

| Tecla | Acción en la home | En la TUI |
|---|---|---|
| `1`..`5` | proyectos, terminal, evidencia, bandeja, tareas | `Prefijo+1..9` enfoca panel |
| `c` | abrir el menú de nueva sesión (el `+`) | `Prefijo+c` crea tab |
| `x` | cerrar la pestaña activa, con el mismo `confirm` | `Prefijo+x` cierra tab |
| `b` | mostrar/ocultar la columna derecha (en móvil, su pestaña) | sin equivalente |
| `r` | refrescar estado, evidencia y git | `r` en los overlays refresca |
| `?` | abrir/cerrar esta ayuda | `Prefijo+?` abre ayuda |

- `n` queda **libre**: en la TUI es «siguiente panel» y la web no tiene paneles que recorrer. `R` también queda libre (en la TUI renombra workspace; la web no renombra).
- `c`, `x` y `b` **son los botones**: el atajo llama a `newButton.click()`, `closeButton.click()` y `toggleRight.click()`, así que heredan `--allow-start`, el `confirm` y el comportamiento móvil sin duplicar lógica. `c` con `--allow-start` apagado deja `status` en `crear requiere --allow-start` en vez de no hacer nada.
- `1..5` usan `setTab` (persiste `store.tab`, lo mismo que el clic) y hacen `scrollIntoView` del bloque. En escritorio las tres columnas ya se ven y las pestañas están ocultas (`display:none`): el dígito deja la sección guardada para un ancho móvil y desplaza la columna; no mueve el foco.
- `r` no recarga el árbol de proyectos (perdería las carpetas abiertas): refresca estado, evidencia y git, y deja `actualizado HH:MM:SS` en `status`.

### 2. El guardián: nunca se roba una tecla al terminal ni a un campo

Un único `keydown` en `document`, que **primero** decide si la tecla le corresponde:

1. si hay un overlay abierto (`#help-view`, `#file-view`, `#new-menu`), sólo `Escape` (y `?` si es la ayuda) actúan; el resto se ignora;
2. si `event.isComposing` (IME) o `event.repeat`, se ignora;
3. si `ctrlKey`, `metaKey` o `altKey`, se ignora (no se pelea con el navegador ni con atajos del sistema);
4. si `event.target.closest(".xterm, textarea, input, select, [contenteditable='true']")` **o** `document.activeElement.closest(...)` cae dentro, se ignora: la tecla sigue su camino al PTY. El doble chequeo cubre el textarea de xterm, que es el caso real;
5. si la tecla está en el mapa, `preventDefault()` y acción; si no, no se toca (una letra suelta fuera del terminal no hace nada).

`terminal-core.js` no se toca y no se usa `attachCustomKeyEventHandler`: la capa de atajos vive en `document` y se aparta sola.

**Cómo se sale del terminal**: `Tab` (el textarea está en el orden de tabulación con `--allow-input`) o un clic. No se agrega una tecla mágica dentro del terminal; interceptar allí (aunque fuera con `Alt`) es exactamente lo que el pedido prohíbe. La ayuda lo dice en una línea.

### 3. Ayuda (`?`): generada desde el mismo mapa

- `home.html` suma un modal `#help-view` (`role="dialog" aria-modal="true"`, oculto) con `#help-keys` (una `<dl>`) y `#help-close`; reusa las clases `.modal`/`.modal-box` del visor de archivo.
- El **mapa vive en Rust** (`serve/home.rs`): `pub const SHORTCUTS: &[Shortcut]` con `{key, label, action}`. `Startup` lo publica como `shortcuts` en `__HOME_BOOT__` (aditivo; hoy son `session` y `capabilities`). La ayuda se pinta desde ese dato y el despacho busca por `event.key` → `action` → tabla de acciones en `home.js`. Así no puede haber deriva entre lo que la ayuda dice y lo que la tecla hace; es el mismo criterio que el registro de `MuxAction` en la TUI.
- Al abrir, se guarda `document.activeElement` y se enfoca `#help-close`; al cerrar (`Escape`, `?` o el botón) se restaura si sigue en el documento. Sin trampa de foco: el resto de la página queda detrás, como el visor de archivo; el orden de tabulación no cambia.
- El contenido: la tabla del punto 1, una línea «funciona con el foco fuera del terminal y de los campos; dentro del terminal las teclas van al PTY (un clic fuera del terminal para salir)» y «Esc cierra».

### 4. Herramienta de verificación: `--press` y `--click` en `harpe browser check`

Para poder probar el teclado de verdad (y no sólo leer el DOM) se agrega entrada real por CDP, en la misma slice y como prerrequisito:

- `--click <selector>` (repetible): `Input.dispatchMouseEvent` (`mousePressed`/`mouseReleased`) en el centro del elemento, después de hacer `scrollIntoView`. Un selector inexistente falla el check con evidencia, no cuelga.
- `--press <tecla>` (repetible): `Input.dispatchKeyEvent` (`keyDown`/`keyUp`); acepta una letra o símbolo imprimible (`a`, `?`, `>`) y `Enter`, `Escape`, `Tab`, `Space`, `Backspace`, flechas. Cualquier otra cosa es error de uso, exit 2, antes de lanzar el navegador.
- Orden: cargar → esperas (`--wait-*`) → clics (en orden) → teclas (en orden) → captura → expectativas. No es inyección de scripts (el check sigue sin evaluar código del usuario): son eventos de entrada reales del navegador.
- Sin campos nuevos en la evidencia ni cambios en las páginas servidas. Si esta pieza no entra, el contrato de UI con teclado queda manual; el resto de los tests no cambia.

### 5. Lo que no cambia

`/terminal`, `/workspace`, `/projects` y `/config` no cargan `home.js`: no ganan atajos. Sin personalización, sin `localStorage` de keybindings (`harpe.home.v1` no suma campos), sin dependencias, sin flags nuevos en `harpe serve`, sin tocar `terminal-core.js` ni la TUI.

## Alcance explícito

- Sin atajos dentro del terminal ni dentro de campos; sin `Alt`/`Ctrl` como escape.
- Sin comandos nuevos: `c`/`x`/`b` son los botones; `1..5` es `setTab`; `r` son los cargadores existentes; la ayuda es lo único nuevo.
- Sin `n` ni `R` (reservadas por la TUI: siguiente panel y renombrar workspace).
- Sin reordenar pestañas, sin cambiar el tope de 3, sin atajos para acuse/congelado/delegación.
- Sin trampa de foco ni `aria-hidden` sobre la página; el modal no cambia el orden de tabulación.
- Sin tocar `/config`, `bots.json`, daemon, protocolo ni esquemas.

## Tests

Unitarios (`harpe-tui/src/serve/home.rs`, lib, +4):
1. `SHORTCUTS`: 10 filas, claves únicas, no vacías y exactamente `1..5`, `c`, `x`, `b`, `r`, `?`; cada `action` está en la lista declarada; labels no vacíos y ≤ 40.
2. `?` y `r` se comparan literalmente (mayúsculas distintas) y ninguna acción tiene dos teclas.
3. Boot: el JSON pasa a tener `session`, `capabilities` y `shortcuts`; cada fila sale con `key/label/action`; sigue sin token, pipe ni ruta (el test actual de 2 claves se actualiza).
4. La tabla no menciona teclas de la TUI que aquí no existen (`n`, `R`, `Prefijo`): el mapa de la web es el declarado.

HTTP (`tests/serve.rs`, +1):
5. `/home` trae `#help-view`, `#help-keys` y `#help-close`, y sigue sin `unsafe-inline`; `/home.js` no usa `innerHTML` y lee `boot.shortcuts`; el boot contiene una fila para `?`.

Herramienta (`tests/browser.rs`, +2):
6. Página local con un `input` y su propio script: `--click "#focus"` enfoca, `--press a` y `--press Enter` dejan `a` y `Enter` en `#keys`; `--expect-text` lo verifica.
7. `--press` con `?`, `Escape` y `Tab` produce esas teclas; una tecla desconocida o un selector inexistente terminan en error corto (sin pánico ni cuelgue).

UI (`tests/home_ui.rs`, +4):
8. A 390 px: `--press 4` deja `#app[data-tab="inbox"]` y la pestaña `bandeja` activa; `--press 1` vuelve a `left`.
9. `?` abre la ayuda (`#help-view` visible) en un check y, en otro, `?` + `Escape` la cierra; el foco vuelve al elemento previo.
10. `--press r` deja `actualizado` en `#status`; `--press c` abre el menú de creación con foco en su primer botón.
11. Con el terminal enfocado (`--click "#term"`), `b` no cambia `aria-expanded` y `?` no abre la ayuda; después `mkdir hq42` + `Enter` crea el directorio (se ve en `/api/files`), probando que las teclas llegaron al PTY y que `4`/`2`/`r` no dispararon secciones ni refresco.

`x` no se prueba automatizado: `closeActive` usa `window.confirm`, un diálogo nativo que `browser check` no maneja; queda en la verificación manual, igual que hoy el botón.

Targets: **159 hoy → 159**. La tabla en la lib y los tests en archivos existentes; no hay archivo de test nuevo.

## Verificación (Windows, PTY real)

1. `cargo test -p harpe-tui --lib serve::home` + `cargo test -p harpe-tui --test serve --test browser --test home_ui` y `target/verify-all.ps1` en 159.
2. `harpe serve --token t --allow-input --allow-start`; con el foco fuera del terminal: `1..5` cambian de sección (a 390 px) y desplazan la columna (en escritorio); `c` abre el menú con foco en el primer botón; `x` cierra con el mismo `confirm`; `b` oculta/muestra la columna; `r` deja `actualizado`; `?` abre y `Esc` cierra.
3. Dentro del terminal: escribir `mkdir prueba` y ver la carpeta en el árbol; `b`, `1` y `?` **no** hacen nada en la home. `Tab` sale del terminal y los atajos vuelven.
4. Con `--allow-input` apagado: el terminal no recibe teclas (es de sólo lectura) y los atajos funcionan con el foco en la página; `x` y `c` responden a `--allow-start`.
5. Un `confirm` abierto o el menú de creación abierto: los atajos no actúan (sólo `Esc` cierra).
6. `/terminal`, `/workspace`, `/projects` y `/config`: ninguna tecla nueva; `?` no abre nada.
7. 390 y 720 px: la ayuda entra sin scroll horizontal y sin tapar los controles; el foco visible se mantiene.
8. Regresiones 0177–0185: árbol, sesiones, diff, bandeja, RDD, tareas y git.

## Consecuencias

- La home se puede operar sin mouse sin inventar un segundo idioma: las teclas que el dueño ya usa en la TUI significan lo mismo aquí, y la ayuda lo deja escrito.
- El terminal conserva todas sus teclas: la capa nueva se aparta ante `.xterm` y ante cualquier campo, y no toca `terminal-core.js`.
- La ayuda se genera del mismo mapa que despacha, así que no puede mentir (el defecto clásico de un overlay de atajos).
- El costo real está en la verificación: sin entrada real, el contrato de teclado no se puede automatizar; `--press`/`--click` es el recorte mínimo y sirve para todas las páginas.
- Queda fuera, explícito: atajos dentro del terminal, reasignación, un modo «teclado» separado, `n`/`R`, y cualquier acción que no exista ya como botón.
