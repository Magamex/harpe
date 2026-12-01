# 0080 — Reconciliar paneles muertos al refrescar

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `3c006a7`

## Contexto

`0075` refrescaba la lista del picker, pero no el árbol de paneles. Si otra
terminal cerraba una sesión que estaba en un tab, el picker dejaba de listarla y
el mux conservaba un panel muerto; un reattach posterior podía fallar al pedir
una sesión que ya no existía. Refrescar debía alinear la vista con el daemon sin
romper el layout cuando no queda nada vivo.

## Decisión

1. **El refresco poda paneles de sesiones ausentes.** Tras releer
   `session.list`, el mux calcula los ids vivos y llama a
   `Workspaces::retain_sessions`. Los paneles cuyo id ya no está se quitan de
   todos los tabs; `prune_empty` elimina tabs/workspaces vacíos y se reengancha
   el tab activo.
2. **Nunca se vacía el árbol.** Si todos los paneles están muertos, no se quita
   ninguno: un layout sin paneles no se puede dibujar ni permite desadjuntar
   con comodidad. Se conserva el último frame y el aviso `sin sesiones`.
3. **El aviso cuenta lo podado.** Un refresco normal dice `picker actualizado`;
   si quitó paneles, `picker actualizado · N muertos`. Si no quedan sesiones en
   el daemon, el picker se cierra con `sin sesiones`.
4. **Sólo se toca el cliente.** No se cierra ninguna sesión, no se llama a
   `session.close`, no se crea nada y no cambia el protocolo. El refresco sigue
   conservando consulta y selección por id (`0075`).

## Alcance explícito

- La reconciliación sólo ocurre al pulsar `r`; no hay vigilancia automática ni
  poda por temporizador.
- Un panel cuyo id sigue en `session.list` aunque el proceso esté muerto no se
  poda: la fuente es la lista del daemon, no el estado del detector.
- Si todas las sesiones desaparecen, los frames quedan como último recurso; el
  operador desadjunta y reinicia. No se inventa un panel vacío.
- No se toca el orden, el filtro, la copia, la creación, el cierre ni los
  delegados.

## Tests

- `tab_management.rs` pasa de 13 a 14: `retain_sessions` quita ids ausentes,
  conserva el foco y no vacía el árbol cuando todos están muertos.
- `picker_filter.rs` conserva los 33 contratos de refresco; la consulta y la
  selección por id no cambian.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all.ps1` en verde (`OK targets: 103`,
  `Failed targets: 0`).

## Verificación (Windows, 2026-11-30)

- PTY real con dos sesiones en un tab. Se cerró una por CLI (`server close`)
  dejando el panel muerto; con el picker abierto, `r` quitó ese panel, dejó
  `TWO`, `session.list` mostró una sesión y la barra avisó
  `picker actualizado · 1 muertos`.
- `Prefijo+d` desadjuntó. El daemon privado, la terminal y el directorio
  aislado bajo `target/` quedaron cerrados y borrados.

## Consecuencias

- `Workspaces::retain_sessions` es la única poda por lista de vivos; cualquier
  refresco futuro debe usarla para no dejar índices inválidos.
- El caso «todo muerto» es deliberadamente conservador: mantiene un layout
  dibujable y delega la salida al operador.
- `0080` no reescribe `0075`: el refresco sigue siendo manual y conserva
  identidad; esta pieza sólo alinea el árbol con la lista.
