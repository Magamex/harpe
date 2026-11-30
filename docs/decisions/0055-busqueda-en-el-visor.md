# 0055 — Búsqueda en el visor adjunto

Fecha: 2026-11-29
Estado: implementado; verificado y commiteado en `e77ab59`

## Contexto

La decisión `0051` dio búsqueda literal al multiplexor y la `0054` documentó
las teclas del visor adjunto, pero el visor seguía sin poder buscar: para
encontrar una línea antigua había que desplazarse con `Mayús+RePág` o con la
rueda. El visor del daemon y el de la CLI comparten `attach_view_with_token`,
así que cubrir esa función cubre los dos puntos de entrada sin tocar el protocolo.

La pieza nueva es llevar la búsqueda al visor compartiendo el estado con el mux
en vez de duplicarlo, y dibujar la barra en el mismo frame que el snapshot.

## Decisión

1. **Estado compartido.** `harpe-client::search` posee `SearchState`, los topes
   de 64 caracteres de consulta y 500 coincidencias, el recorte por carácter y
   `viewer_search_action`. `harpe-tui::search` reexporta el mismo tipo: el mux y
   el visor tienen idéntica semántica de coincidencias congeladas, sin una
   segunda implementación que pueda divergir.
2. **Coincidencias congeladas.** La lista se recalcula sólo al teclear, al
   borrar o al abrir; la salida nueva del hijo no mueve la selección bajo los
   pies del usuario. La búsqueda es literal, ignora mayúsculas, une filas
   envueltas y alcanza el scrollback por encima de la pantalla visible.
3. **Abrir empieza limpio.** `restart()` sustituye a `open()` en los dos
   puntos de entrada: abre la barra y descarta consulta, coincidencias e índice
   anteriores. En el mux reemplaza el triple `clear`/`set_matches`/`open` que
   ya tenía el mismo efecto. Así reabrir con `F2` muestra `/  ?0` y nunca
   arrastra el `/zanahoria  ?2/2` de la búsqueda previa.
4. **Teclas propias del visor.** `F2` abre o cierra, `F3` y `Mayús+F3`
   recorren con vuelta, `Enter` salta a la línea encontrada y `Esc` cierra sin
   saltar.
   Con la barra abierta, cualquier otra tecla se consume: ni llega al PTY ni
   cambia el historial. El chord de desadjunción se decide antes y se reporta
   como `Pass`, así que `Ctrl+Shift+Q` sigue desadjuntando. Pegado, ratón y
   foco se descartan mientras la barra está abierta; el resize sigue activo.
5. **Un solo frame, caché intacta.** `Renderer::draw_if_changed_with_bar`
   pinta la barra sobre el snapshot en el mismo `draw`; cambiar el texto
   fuerza un redibujado aunque el PTY esté quieto, y cambiar entre barra y
   ayuda también. Con la barra cerrada no hay fuerza: los frames en reposo
   siguen saltándose por versión y por FPS. La barra es una sola línea, con
   `…` al recortar y sin saltos que puedan filtrarse al hijo.
6. **Ayuda coherente.** La tabla del visor nombra ahora `F2` y `F3` junto a
   `F1` y `Ctrl+Shift+Q`. No hay marcador en el título: recortar la búsqueda no
   es geometría de la vista (a diferencia de `?i/n` en el mux).
7. **Sin piezas nuevas.** Sin daemon, protocolo, hooks, configuración global,
   escritura, dependencias ni llamada a modelo. `harpe agents` y el visor de
   replay offline quedan como estaban.

## Interfaz

```text
F2            abre o cierra la barra de búsqueda del visor
F3            siguiente coincidencia (con vuelta)
Mayús+F3      coincidencia anterior (con vuelta)
Enter         salta a la coincidencia actual y deja la barra abierta
Backspace     borra el último carácter de la consulta
Esc / F2      cierra sin saltar
Ctrl+Shift+Q  desadjunta aunque la barra esté abierta
```

## Alcance explícito

- La barra no se persiste: reconectar empieza sin consulta.
- No hay resaltado de coincidencias en el grid; el marcador `?N/M` vive en la
  barra (y en el título del mux, que ya existía).
- El modo copia sigue siendo exclusivo del mux (`0052`).
- No se exhiben notas, rutas, hashes ni contenido del repo en la barra.

## Tests

- `crates/harpe-client/tests/viewer_search.rs`: 6 contratos — consulta acotada
  y coincidencias congeladas ante nueva salida; reabrir limpio; navegación con
  vuelta y consulta vacía sin coincidencias; teclas dedicadas sin fuga al hijo
  y chord de salida pass-through; búsqueda en scrollback antes y después de un
  resize; barra de una sola línea recortada por carácter.
- `crates/harpe-client/src/render.rs`: 2 contratos — la barra reemplaza a la
  ayuda sin dejar restos y el texto nuevo fuerza un frame; cerrar la barra no
  rompe la caché de frames en reposo.

## Verificación (Windows, 2026-11-29)

- Tests primero: los contratos fallaron antes de la implementación con
  `unresolved import harpe_client::search`. Un fallo intermedio mostró que la
  caché de render no repintaba al teclear con el PTY quieto; se corrigió con el
  texto de la barra como clave de invalidación. Otro fallo mostró que reabrir
  arrastraba la consulta anterior; se corrigió con `restart()` en ambos
  llamadores.
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
  -D warnings`, `target/verify-all.ps1` (`OK targets: 94`, `Failed targets: 0`)
  y `cargo build --release`: en verde. Los seis contratos del mux
  (`scrollback_search.rs`) siguen en verde tras compartir el estado.
- Comprobación interactiva con un daemon privado, un PTY de Orca y una sesión
  que emite dos marcas `ZANAHORIA` en scrollback:
  - `F2` (`ESC O Q`) abrió `/  ?0`.
  - Teclear `zanahoria` mostró `/zanahoria  ?1/2` sin que el prompt del hijo
    recibiera ninguna tecla.
  - `F3` (`ESC O R`) pasó a `?2/2` y `Mayús+F3` (`ESC [1;2R`) volvió a `?1/2`.
  - `Enter` saltó sin cerrar la barra ni hacer eco en el hijo; `Esc` la cerró.
  - Un segundo `F2` mostró `/  ?0`: la consulta anterior no se reutilizó.
  - `F1` abrió la ayuda con `F2` y `F3` en la tabla; `q` la cerró sin eco y
    `echo LLEGÓ_AL_HIJO` llegó al prompt después.
  - La CLI de Orca no sintetiza modificadores en `terminal send`, así que
    `Ctrl+Shift+Q` se cubre con el contrato y con el orden de ramas del bucle.
- Terminal cerrada y daemon privado apagado; sin pushes.

## Consecuencias

- Buscar en el visor cuesta lo mismo que en el mux: una capa de estado, una
  tabla de teclas y un overlay, todos compartidos.
- Al cambiar un límite o una tecla de búsqueda, mux y visor cambian juntos.
- La caché de render distingue ahora el tipo de overlay, así que añadir otro
  no obliga a repensar el redibujado.
