# 0079 — Cerrar varias sesiones seleccionadas

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `b2dad07`

## Contexto

El picker permite seleccionar varias filas con Espacio, pero `0073` sólo cerraba
la fila enfocada con `x`. Para retirar un grupo había que repetir el flujo fila
por fila. La selección ya excluía filas ocultas por el filtro y `Workspaces` ya
sabía podar tabs vacíos; faltaba una acción de lote con confirmación y una
política clara ante delegados, último panel y errores parciales.

## Decisión

1. **`x` cierra una, `X` cierra la selección.** `x` conserva el comportamiento
   de `0073`; `X` toma las filas **visibles** seleccionadas y, si no hay
   ninguna, cae a la fila enfocada. Con la barra abierta ambas son texto.
2. **Una sola confirmación para el lote.** `PendingClose` guarda ids y un
   detalle; el modal muestra `¿cerrar <id>?` o `¿cerrar N sesiones?` y la lista
   corta de ids. `y` confirma; `n`/`Esc` vuelven a la lista.
3. **Reglas antes de tocar el daemon.** Se deduplican ids, se descartan los que
   ya no están en `infos`, se rechaza el lote completo si incluye cualquier
   panel delegado y se rechaza si contiene **todos** los paneles del árbol del
   mux. Un lote que no toca el árbol se permite.
4. **Cierre secuencial y resultado honesto.** Se envía `session.close` por id;
   los éxitos se quitan de mapas y tabs; al final se poda el árbol y se
   reengage el tab activo si cambió. Si todo sale bien, el picker se cierra y
   avisa `N sesiones cerradas`; si hay fallos parciales, se cierran los éxitos,
   se informa `cerradas X · N falló: motivo` y no se reintenta solo. Si no se
   cerró ninguna, el picker queda abierto con el error.

## Alcance explícito

- No se cierran delegados en lote; el aviso manda a `harpe server close` con
  token y aprobación.
- No hay deshacer, cierre en segundo plano ni confirmación por sesión.
- Un lote que deja el mux sin paneles se rechaza; una sesión que no está en el
  árbol se puede cerrar aunque sea la única de la lista.
- La copia, el filtro, el orden, el refresco y la creación no cambian; el
  protocolo sigue siendo `session.close`.

## Tests

- `picker_filter.rs` pasa de 31 a 33: `X` sobre dos seleccionadas devuelve el
  lote y el título plural; `X` con la barra abierta es texto. El contrato de
  `x` se actualiza al lote de un id.
- `tab_management.rs` conserva la poda de tabs/workspaces de `0073`.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all.ps1` en verde (`OK targets: 103`,
  `Failed targets: 0`).

## Verificación (Windows, 2026-11-30)

- PTY real con tres sesiones en un tab: se seleccionaron las dos primeras,
  `X` mostró `¿cerrar 2 sesiones? y/N`, `y` dejó un solo panel y
  `session.list` pasó de 3 a 1; la barra mostró `2 sesiones`.
- En el mismo mux, `x` + `y` sobre el último panel mostró
  `no se puede cerrar el último panel del mux`; la sesión siguió viva.
- `Prefijo+d` desadjuntó. El daemon privado, la terminal y el directorio
  aislado bajo `target/` quedaron cerrados y borrados.

## Consecuencias

- `PendingClose` ahora es un lote; el renderizador muestra plural y una lista
  acotada; el mux deduplica y decide antes de ejecutar.
- Cualquier política nueva (por ejemplo, cerrar delegados con token) debe
  cambiar el guardarraíl del lote, no saltarse el aviso.
- `0079` no reescribe `0073`: el cierre individual conserva su flujo; el lote
  reutiliza la misma confirmación, poda y reenganche.
