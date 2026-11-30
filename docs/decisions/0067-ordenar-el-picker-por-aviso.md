# 0067 — Ordenar el picker por aviso

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `e5f368b`

## Contexto

`0065` y `0066` hicieron que el picker filtrara por evidencia y mostrara los
markers, pero el orden seguía siendo el que devolvía `session.list`. Ese orden
no es una decisión del cliente: en las pruebas apareció como orden de creación
en una corrida y como otro orden en la siguiente. Un agente bloqueado o
esperando decisión podía quedar en cualquier fila, y el operador tenía que
buscarlo con `/estado:bloqueado` o con `Prefijo+g`.

## Decisión

1. **Partición estable, aviso primero.** Antes de construir el `Picker` se
   ordenan las entradas con una partición estable: primero las que cumplen
   `AgentRow::blocked()` (`needs_decision` o workflow `NeedsDecision`) y luego
   el resto en el orden exacto del daemon. No se ordena por severidad,
   revisión ni nombre; no hay comparador alfabético que invente un orden.
2. **El cursor arranca en la primera fila.** Como el `Picker` nace con cursor
   cero, el primer aviso queda enfocado al abrir. `Enter` sigue confirmando la
   fila enfocada y Espacio/clic no cambian.
3. **`--plain` no reordena.** Ese modo oculta el estado y la evidencia, así que
   un orden que depende de ellos sería invisible e inexplicable. En `--plain`
   se conserva el orden del daemon; el filtro de `0065` sigue funcionando.
4. **Sin teclas ni órdenes nuevas.** No hay toggle de orden, no se toca el
   daemon y no cambia `session.list`. La partición vive en
   `picker::notice_first` y el mux la llama sólo cuando no es `--plain`.

## Alcance explícito

- Un panel `off` también puede ir primero si su detector o su workflow piden
  decisión; el aviso no lo apaga el perfil, igual que `Prefijo+g`.
- Los paneles `Done` que sólo esperan input no son aviso: `blocked()` no los
  considera bloqueados.
- El orden se calcula al abrir el picker, con la evidencia de ese momento; no
  se reordena en vivo mientras el overlay está abierto.
- No se añade ordenar por severidad, por recursos ni por antigüedad del aviso;
  `Prefijo+g` sigue siendo el salto al aviso más antiguo entre paneles.

## Tests

- `picker_filter.rs` pasa de 13 a 14 contratos: la partición conserva el orden
  relativo de los avisos y del resto, tanto con `needs_decision` como con
  workflow `NeedsDecision`.
- El módulo de `mux_run` añade un contrato que comprueba que el picker pone el
  aviso primero y que `--plain` conserva el orden del daemon.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all.ps1` en verde (`OK targets: 102`,
  `Failed targets: 0`).

## Verificación (Windows, 2026-11-30)

- PTY real con un daemon privado, tres sesiones `cmd.exe` y un perfil mixto:
  panel `equilibrado` con una tarea cuyo `## Pendiente` pedía decisión, panel
  `minimo` y panel `off`. El orden del daemon era `off, equilibrado, minimo`.
- Con el picker abierto, la fila `equilibrado` apareció primera con
  `+ rev:alto a:2 d:2 p:decidir`; después quedaron `off` y `minimo` en su orden
  relativo. `/estado:bloqueado` dio `?1/1`.
- En `--plain`, las filas coincidieron con el orden del daemon
  (`equilibrado, minimo, off` en esa corrida) y `/estado:bloqueado` siguió
  dando `?1/1`.
- `Prefijo+d` desadjuntó. El daemon privado, la terminal de verificación y el
  directorio aislado bajo `target/` quedaron cerrados y borrados.

## Consecuencias

- `notice_first` usa `slice::sort_by_key`, que es estable; si mañana se quiere
  ordenar por severidad, debe ser otra partición declarada y probada, no un
  criterio implícito en el mismo comparador.
- El orden es una decisión de vista: `session.list`, `harpe agents`, los ids y
  los tokens no cambian.
- `0067` no reescribe `0065` ni `0066`: el filtro y los markers siguen igual;
  esta pieza sólo elige qué fila se ve primero.
