# 0056 — Copia en el visor adjunto

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `beaeedb`

## Contexto

La decisión `0052` dio al multiplexor un modo copia vi con selección por teclado
y ratón, y la `0055` cerró la búsqueda del visor adjunto. El visor compartido
(`attach_view_with_token`, usado por el daemon y por `harpe view`) todavía no
podía copiar: había que seleccionar con el ratón del sistema o transcribir a mano.
Copiar y pegar en un panel ajeno ya estaba resuelto en el mux; aquí faltaba la
misma operación sobre el visor, sin duplicar la semántica del modo copia.

La pieza nueva lleva el modo copia al visor moviendo el estado puro a
`harpe-client`, compartiéndolo con el mux y dibujando la selección y el estado
en el mismo frame del snapshot.

## Decisión

1. **Estado compartido.** `harpe-client::copy` posee ahora `CopyState`,
   `CopyPoint`, `copy_action`, `copy_marker`, `point_at`, `selection_rows`,
   `copy_bounds` y `write_clipboard`. `harpe-tui::copy` reexporta el mismo módulo:
   el mux y el visor tienen idénticos topes, normalización de rangos y handoff al
   portapapeles, sin una segunda implementación que pueda divergir.
2. **Tecla propia del visor.** `F4` entra y sale del modo copia. Ya con el modo
   abierto, `h/j/k/l` y flechas mueven, `v` o `Espacio` marcan, `y`, `Y` o
   `Enter` copian, `Esc` cancela la selección y una segunda `Esc` sale, `q` sale,
   `0` y `$` van a los bordes, `RePág`/`ReAv` desplazan también el historial.
   Las teclas modificadas se ignoran para no quitar sentido a los atajos del
   terminal.
3. **Consumo y desadjunción.** Con el modo abierto, cada tecla se consume salvo
   `Ctrl+Shift+Q`: el chord se decide antes, se reporta como `Pass` y sigue
   desadjuntando. Pegado, ratón ajeno al modo y foco no llegan al PTY mientras
   la barra está abierta; el resize sigue activo.
4. **Selección sobre el viewport.** El punto inicial es la línea más antigua
   visible. `copy_bounds` traduce el `display_offset` a líneas lógicas
   negativas; `selection_rows` recorta a filas y columnas visibles sin scroll
   horizontal. Un punto sin marcar copia la línea completa; con marca se copia
   el rectángulo inclusivo.
5. **Un solo frame, caché intacta.** `Overlay::Copy` pinta la selección con
   `Modifier::REVERSED` y la barra de estado en el mismo `draw` que el snapshot.
   `draw_if_changed_with_copy` usa el texto y las filas como firma: mover la
   cabeza fuerza un frame aunque el PTY esté quieto; salir del modo restaura la
   caché de FPS y versión en reposo. Cambiar entre copia, búsqueda y ayuda
   también fuerza un frame.
6. **Recibo acotado.** El estado dice `copia · copiadas N líneas · M bytes` o
   `portapapeles: <error acotado>`. Nunca incluye el texto seleccionado. El aviso
   sobrevive al key-release que sigue al `y` en Windows: `clears_copy_notice`
   sólo responde a `Press`. El portapapeles es el mismo comando corto del SO del
   mux; el texto viaja por stdin, no en argumentos, y no se escribe ningún
   archivo.
7. **Ayuda coherente.** La tabla del visor nombra `F4` junto a `F1`, `F2` y
   `F3`. No hay marcador en el título del visor: la barra de estado es suficiente
   y el visor no tiene título propio que pueda tocar el mux.
8. **Sin piezas nuevas.** Sin daemon, protocolo, hooks, configuración global,
   escritura, dependencias ni llamada a modelo. `harpe agents`, el replay
   offline y las decisiones de flujo quedan como estaban.

## Interfaz

```text
F4            entra o sale del modo copia del visor
h/j/k/l       mueve la cabeza (también con flechas)
v / Espacio   marca o desmarca desde la cabeza
y / Y/Enter   copia al portapapeles y sale del modo
Esc           cancela la selección; si no hay marca, sale del modo
q             sale del modo
0 / $         primera / última columna visible
RePág/ReAv    página de historial, mueve la cabeza y el visor
Ctrl+Shift+Q  desadjunta aunque el modo copia esté abierto
```

## Alcance explícito

- El modo no se persiste: reconectar empieza sin selección.
- No se resaltan coincidencias de búsqueda aquí; eso sigue siendo una pieza
  distinta.
- El marcador `copia Nc` / `copia NL` sigue siendo exclusivo del mux.
- No se exhiben notas, rutas, hashes ni contenido del repo en la barra.
- El portapapeles del sistema depende de las herramientas ya presentes en el SO;
  no se instala nada.

## Tests

- `crates/harpe-client/tests/viewer_copy.rs`: 5 contratos — `F4` alterna, el
  chord pasa y los key-releases se ignoran; el estado compartido normaliza el
  rectángulo sin guardar texto; `selection_rows` respeta el viewport sin scroll
  horizontal; la barra y la selección reemplazan a la de búsqueda en un mismo
  frame; salir conserva la caché en reposo y el aviso no lo borra un release.
- `crates/harpe-client/src/render.rs`: contratos de caché de overlay ampliados
  con el tipo `Copy`.
- `crates/harpe-tui/tests/copy_mode.rs`: los contratos del mux siguen en verde
  tras la reexportación.

## Verificación (Windows, 2026-11-30)

- Tests primero: los contratos fallaron antes de la implementación con
  `unresolved import harpe_client::copy` y `draw_if_changed_with_copy` ausente.
  Un fallo intermedio mostró que el aviso de copia se borraba con el key-release
  posterior a `y`; se corrigió con `clears_copy_notice`.
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
  -D warnings`, `target/verify-all.ps1` (`OK targets: 95`, `Failed targets: 0`)
  y `cargo build --release`: en verde.
- Comprobación interactiva con un daemon privado, un PTY de Orca y una sesión
  que emite `COPIA_UNO`, `COPIA_DOS` y `COPIA_TRES` antes de quedar en prompt:
  - `F1` (`ESC O P`) mostró la ayuda con la línea `F4`; `q` la cerró sin eco.
  - `F4` (`ESC O S`) abrió `copia · línea 0 col 0 · v marca · y copia · Esc sale`.
  - `j`/`l` llevaron a `línea 1 col 1`; `khvj$` marcó desde `(0,0)` y mostró
    `marcado` con el rectángulo invertido en el frame.
  - `y` copió dos líneas: la barra mostró `copiadas 2 líneas · 19 bytes` y
    `Get-Clipboard` devolvió exactamente `COPIA_UNO` y `COPIA_DOS`. El aviso
    sobrevivió al release de la tecla.
  - `F4` y `F4` alternaron entrada y salida; `v`, `Esc` canceló la marca sin
    salir y la segunda `Esc` cerró el modo.
  - Tras salir, `echo LLEGO` + `Enter` llegaron al prompt y el hijo respondió
    `LLEGO`, sin fugas desde el modo copia.
  - La CLI de Orca no sintetiza ratón ni modificadores en `terminal send`: el
    clic/arrastre se cubre con los contratos de `point_at` y `selection_rows`, y
    `Ctrl+Shift+Q` con el contrato y el orden de ramas del bucle.
- Terminal cerrada y daemon privado apagado; sin pushes.

## Consecuencias

- Mux y visor comparten ahora búsqueda y copia; cambiar un límite o una tecla
  afecta a los dos.
- El render distingue tres overlays (ayuda, barra, copia), así que el siguiente
  no necesita rediseñar la caché.
- El aviso de copia introdujo una regla nueva: los key-releases no consumen el
  estado visible del visor.
