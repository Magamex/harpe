# 0073 — Cerrar una sesión desde el picker

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `60da18c`

## Contexto

`0068` permitió crear sesiones desde el picker, pero no retirarlas: `[x] cerrar`
cierra un tab del cliente, no mata el proceso, y para terminar una sesión había
que volver a `harpe server close`. El daemon ya expone `session.close`; faltaba
una confirmación visible y podar el árbol de paneles sin dejar conexiones
muertas.

## Decisión

1. **`x` pide confirmación antes de cerrar.** Sobre la fila enfocada y visible,
   `x` abre un modal `Cerrar sesión` con `¿cerrar <id corto>? y/N` y el comando.
   `y` devuelve `PickerInput::Close(id)`; `n` o `Esc` vuelven a la lista. Con la
   barra de filtro o el formulario abiertos, `x` sigue siendo texto.
2. **Sólo sesiones humanas.** Si el `SessionInfo` está marcado `delegated` o el
   mux tiene un token para ese id, no se llama al daemon: se avisa
   `panel delegado: usa harpe server close`. Cerrar un panel ajeno sigue
   requiriendo token y aprobación explícita por la CLI.
3. **No se cierra el último panel del mux.** Si la sesión está en el árbol y es
   el único panel, se rechaza con `no se puede cerrar el último panel del mux`;
   el picker y la sesión siguen vivos. Cerrar sesiones que no están en el árbol
   sí se permite.
4. **El árbol se poda.** Al confirmar, el mux envía `session.close`, quita el
   id de `infos`, `states`, pasos, anotaciones y traza, lo elimina de todos los
   tabs y llama a `prune_empty`; si cambió el árbol, reengancha el tab activo.
   Si el tab activo queda vacío, se elimina y se activa un vecino. Sólo entonces
   se cierra el picker y se avisa `sesión cerrada`.
5. **Errores sin efectos a medias.** Si el daemon rechaza el cierre o el pipe
   falla, se muestra un aviso y el picker sigue abierto; no se toca el árbol ni
   se reintenta solo. `session.close` ya existía: no hay protocolo nuevo.

## Alcance explícito

- No hay cierre múltiple, deshacer ni restauración de la sesión cerrada; el
  proceso termina como con `server close`.
- No se cierran paneles delegados desde el mux, ni siquiera con token; esa
  operación conserva su confirmación por CLI.
- Un panel `off` es una sesión humana y se puede cerrar; `--plain` también
  permite `x` porque el aviso es una acción, no un dato de agente.
- El cierre no toca `session.list` más allá de la sesión, no cambia el orden del
  picker ni el layout de los tabs que quedan.

## Tests

- `tab_management.rs` pasa de 12 a 13 contratos: `remove_session` quita el id de
  todos los tabs, ajusta el foco y `prune_empty` elimina tabs/workspaces vacíos
  sin dejar índices inválidos.
- `picker_filter.rs` pasa de 23 a 26: `x` abre la confirmación y `y` devuelve el
  id, `n`/`Esc` cancelan sin cerrar el picker, y `x` es texto con la barra
  abierta.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all.ps1` en verde (`OK targets: 103`,
  `Failed targets: 0`).

## Verificación (Windows, 2026-11-30)

- PTY real con tres sesiones en un tab: el picker filtró `ONE`, `x` mostró
  `¿cerrar d3c32829? y/N`, `n` volvió a la lista y `y` cerró la sesión. El tab
  quedó con `TWO` y `THREE`, `session.list` pasó de 3 a 2 y la barra mostró
  `sesión cerrada`.
- PTY con una sola sesión y un solo panel: `x` + `y` mostró
  `no se puede cerrar el último panel del mux`; la sesión siguió en
  `session.list` y el panel siguió vivo.
- PTY con un panel delegado creado por `server delegate` y su token: `x` + `y`
  mostró `panel delegado: usa harpe server close`; las dos sesiones siguieron
  listadas.
- `Prefijo+d` desadjuntó. Los daemons privados, las terminales de verificación
  y los directorios aislados bajo `target/` quedaron cerrados y borrados.

## Consecuencias

- `Workspaces::remove_session` y `pane_count` concentran la poda; cualquier
  otra acción que cierre sesiones debe usarlas y reenganchar si el árbol cambió.
- `PickerInput::Close` mantiene el picker puro; `PendingClose` sólo guarda id y
  etiqueta para el modal, nunca un token.
- `0073` no reescribe `0068`: crear y cerrar comparten picker y confirmación,
  pero son acciones separadas; el resto del flujo no cambia.
