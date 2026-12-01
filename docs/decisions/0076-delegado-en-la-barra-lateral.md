# 0076 — Marcar delegados en la barra lateral

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `76292fb`

## Contexto

`0074` marcó los paneles delegados en el picker, pero `harpe agents` seguía
mostrando una sesión delegada como cualquier otra. El operador sólo veía la
condición `[ajeno]` al entrar al mux o al intentar cerrarla; `SessionInfo` ya
traía `delegated` y la barra lateral lo descartaba al construir `AgentRow`.

## Decisión

1. **`AgentRow` conserva `delegated`.** `from_info` lo copia de `SessionInfo`;
   `for_picker` nace en `false` y el picker lo rellena con su propio flag. El
   marcador es el mismo hecho de permisos, no estado del detector.
2. **La fila muestra `[delegado]`.** Se pinta después de la etiqueta, con color
   cian y sin desplazar la fila de metadatos. El filtro, el orden y la selección
   no cambian.
3. **El detalle lo dice sin añadir una línea.** La línea `state:` pasa a
   `state: Working · delegado: sí` para no empujar `needs decision` fuera de las
   terminales chicas; el texto sigue siendo acotado y sin tokens.
4. **También en `--plain`.** `--plain` apaga iconos y evidencia de agente, no la
   condición de delegación; el panel del mux ya la conserva. Sin daemon,
   protocolo, hooks ni configuración global nuevos.

## Alcance explícito

- No se muestra el token, el motivo, el worktree, el candidato ni la tarea; sólo
  el booleano `delegated`.
- No se añade un prefijo de filtro para delegados; el marcador es visual y el
  detalle explica la condición. `delegado:` seguiría siendo texto libre.
- La copia `y`/`c` no cambia: copia id o detalle; el detalle incluye la línea
  `state` con el sufijo, no un campo nuevo.
- Las sesiones humanas no llevan el marcador ni el sufijo.

## Tests

- `agents_dashboard.rs` pasa de 18 a 19 contratos: una sesión delegada se marca
  `[delegado]` en la fila y `state: ... · delegado: sí` en el detalle; una
  humana no.
- `picker_filter.rs` y el contrato de `picker_entries` siguen cubriendo el
  marcador del picker; el campo nuevo de `AgentRow` no cambia filtros.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all.ps1` en verde (`OK targets: 103`,
  `Failed targets: 0`).

## Verificación (Windows, 2026-11-30)

- El panel delegado se creó y ejercitó en PTY en `0073`; esta pieza se verificó
  con el contrato de `TestBackend` de la barra lateral, que comprueba el
  marcador y la línea de detalle en el buffer renderizado. No se repitió el
  montaje del worktree para una marca de texto.
- Daemons, terminales y directorios aislados de las piezas anteriores quedaron
  cerrados y borrados; el árbol quedó limpio.

## Consecuencias

- Cualquier constructor nuevo de `AgentRow` debe declarar `delegated`; el
  compilador lo exige.
- La fila del sidebar y el detalle leen el mismo booleano que el picker, así que
  ambos no pueden divergir sobre la condición de delegación.
- `0076` no reescribe `0074`: el picker conserva su propio flag y su marcador;
  la barra lateral gana la misma información.
