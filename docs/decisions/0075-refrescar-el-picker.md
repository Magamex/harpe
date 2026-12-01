# 0075 — Refrescar el picker

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `cf07a08`

## Contexto

El picker es una foto de `session.list` tomada al abrirlo. Si otra terminal
creaba una sesión, o el daemon cerraba una, había que salir y volver a abrir el
overlay. Ahora que el propio picker crea (`0068`) y cierra (`0073`), la lista
puede quedar desactualizada incluso sin salir del mux.

## Decisión

1. **`r` recarga la lista.** Con la barra de filtro y los modales cerrados, `r`
   pide otro `session.list`, reconstruye la evidencia y reemplaza las filas.
   Con la barra abierta `r` es texto; dentro del formulario o del `y/N` no se
   interpreta.
2. **La consulta y la selección sobreviven.** `replace_entries` guarda el id
   enfocado, reemplaza las filas, conserva las selecciones que todavía existen,
   recalcula el filtro y devuelve el cursor a ese id; si desapareció, cae a la
   primera fila visible. Los ids nuevos entran en el orden de `0067`.
3. **Sin filas, se cierra el picker.** Si el daemon ya no tiene sesiones, el
   overlay se cierra y se avisa `sin sesiones`; el mux conserva sus paneles y no
   mata nada. Un refresco normal avisa `picker actualizado`.
4. **El pie lo anuncia.** La ayuda del pie pasa a
   `?i/n · r actualiza · ↑↓ · espacio · Enter · Esc`; el pie del filtro abierto
   no lo muestra porque `r` ahí es texto. No hay cambio de protocolo ni de
   daemon: `session.list` ya existía.

## Alcance explícito

- Refrescar no repara paneles de sesiones cerradas fuera del mux: sólo actualiza
  la lista del picker. Cerrar una sesión que está en un tab sigue siendo trabajo
  de `0073` o de un reattached posterior.
- No hay refresco automático por temporizador; el operador decide con `r` para
  no convertir el overlay en un watcher.
- `--plain` conserva `r` y el pie; no se muestran estados ni evidencia nuevos.
- No se toca el layout, los tokens, el orden por aviso, la copia, el cierre ni
  la creación.

## Tests

- `picker_filter.rs` pasa de 27 a 29 contratos: `r` sólo pide refresco con la
  barra cerrada, y `replace_entries` conserva query/selección/cursor por id,
  descarta ids desaparecidos y cae a la primera fila visible.
- El helper `load_picker_entries` concentra la recarga; `open_picker` lo usa
  para abrir, así que abrir y refrescar no pueden divergir en evidencia ni
  perfiles.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all.ps1` en verde (`OK targets: 103`,
  `Failed targets: 0`).

## Verificación (Windows, 2026-11-30)

- PTY real con un daemon privado y una sesión `ONE`. Con el picker abierto se
  creó `TWO` desde otra CLI sobre el mismo pipe; `r` pasó de `?1/1` a `?1/2` y
  mostró las filas `ONE` y `TWO` con el pie `r actualiza`.
- `Prefijo+d` desadjuntó. El daemon privado, la terminal de verificación y el
  directorio aislado bajo `target/` quedaron cerrados y borrados.

## Consecuencias

- Cualquier recarga del picker debe pasar por `load_picker_entries`; el
  `replace_entries` conserva la identidad por id y evita saltos de cursor.
- El pie normal es ahora la ayuda contextual de la lista; la tabla de `harpe
  keys` sigue siendo la referencia completa de teclas globales.
- `0075` no reescribe `0068`/`0073`: crear y cerrar siguen igual; refrescar sólo
  vuelve a leer el estado que ya existía.
