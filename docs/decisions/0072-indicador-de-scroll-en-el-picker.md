# 0072 — Indicador de scroll en el picker

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `d1c51da`

## Contexto

El picker dibuja como máximo 12 filas y mueve la ventana para seguir al cursor,
pero no mostraba cuántas filas había ni en qué tramo estaba. Con más de 12
sesiones, `↑`/`↓` parecían no tener fondo y no había forma de saber si faltaba
algo arriba o abajo. El pie con la barra abierta ya mostraba `?i/n`; cerrado,
sólo había una ayuda de teclas.

## Decisión

1. **El título muestra el tramo visible.** Cuando las filas visibles superan el
   alto de la lista, el título pasa de `Nuevo tab` a `Nuevo tab · 1-12/14`; al
   bajar, el tramo se mueve a `2-13/14` y luego `3-14/14`. Si todo cabe, no se
   añade nada.
2. **El pie muestra la posición enfocada.** Cerrrado el filtro, el pie queda
   `?i/n · ↑↓ mover · espacio · Enter · Esc`; un overlay angosto conserva al
   menos `?i/n`. Con la barra abierta se mantiene el pie de `0065`, que ya
   incluía consulta y posición.
3. **El formulario no muestra tramo.** Mientras `n` está abierto, el título es
   el de la sesión nueva; el rango pertenece a la lista que el formulario tapa.
4. **Sin teclas ni navegación nuevas.** El cursor sigue envolviendo con
   `rem_euclid`; el ratón y `window_start` no cambian. No hay barra de scroll ni
   paginación, sólo texto. Sin daemon, protocolo, hooks ni configuración global.

## Alcance explícito

- El rango usa las filas **visibles** después del filtro, no todas las
  sesiones; `?0` sigue apareciendo cuando el filtro no deja nada.
- El título no se recorta a un ancho mínimo; en terminales muy chicas el bloque
  ya recorta el texto como cualquier título de ratatui.
- No se muestra el total del daemon cuando hay filtro: el número es el de filas
  que el operador puede recorrer.
- `--plain` conserva el indicador: es geometría de la vista, no estado del
  agente.

## Tests

- `picker_filter.rs` pasa de 22 a 23 contratos: tramo `1-2/3` y `2-3/3` según
  el cursor, título con rango, pie `?3/3` en ancho chico y ayuda en ancho
  grande, y ausencia de rango con el formulario abierto.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all.ps1` en verde (`OK targets: 103`,
  `Failed targets: 0`).

## Verificación (Windows, 2026-11-30)

- PTY real con 14 sesiones en el daemon y un solo panel en el mux. Al abrir el
  picker, el título mostró `Nuevo tab · 1-12/14` y el pie `?1/14`.
- Doce `↓` movieron a la fila 13: `Nuevo tab · 2-13/14` y `?13/14`. Un `↑` desde
  la primera fila envolvió a la última: `Nuevo tab · 3-14/14` y `?14/14`.
- `Prefijo+d` desadjuntó. El daemon privado, la terminal de verificación y el
  directorio aislado bajo `target/` quedaron cerrados y borrados.

## Consecuencias

- `Picker::window_label`, `Picker::title` y `Picker::footer` concentran la
  geometría; el renderizador no vuelve a calcular rangos.
- El pie normal ya no lista `selecciona/confirma/cancela` completos; el orden
  `↑↓ · espacio · Enter · Esc` conserva las teclas y deja sitio a `?i/n`.
- `0072` no cambia `0065`–`0071`: el filtro, la evidencia, el orden, la copia y
  la creación siguen igual; sólo se hace visible la ventana que ya existía.
