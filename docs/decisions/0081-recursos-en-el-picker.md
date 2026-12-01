# 0081 — Recursos en el picker

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `a2529ae`

## Contexto

Los títulos del mux y `harpe agents` muestran memoria, CPU sumada e hijos por
panel, pero el picker sólo llevaba id, evidencia y comando. Al elegir entre dos
sesiones parecidas no se veía cuál pesa más. El dato ya viajaba en
`SessionInfo.usage`; `PickerEntry` lo descartaba al construir la fila.

## Decisión

1. **La fila copia el muestreo del daemon.** `picker_entries` pasa
   `info.usage` a `AgentRow` y `body_line` añade `memory · cpu% · Np` antes del
   comando, usando `format_resources` (el mismo formato del título y del
   detalle).
2. **El cero no ensucia.** Si memoria, CPU e hijos son cero, no se añade nada;
   una sesión recién creada o sin muestra no inventa un `0 B · 0.0% · 0p`.
3. **También en `--plain`.** Es un dato de recursos del panel, no estado de
   agente; el modo tmux puro ya conserva el panel de recursos en el título y
   aquí mantiene el mismo criterio.
4. **Sin actualización propia.** El picker usa la última muestra del daemon; el
   refresco `r` (`0075`) vuelve a leerla. No hay muestreo adicional, proceso,
   archivo, protocolo ni tecla nueva.

## Alcance explícito

- No se muestran límites de scrollback, PID ni uso por hijo individual; sólo el
  resumen que ya publica `session.list`.
- La CPU puede superar 100% en multicore, igual que en los títulos; no se
  normaliza.
- No se colorea por consumo ni se ordena por recursos; el orden sigue siendo el
  de `0067`.
- La copia `y`/`c` no incluye recursos en el id ni en el comando; el detalle de
  la barra lateral sigue siendo la vía para el desglose.

## Tests

- `picker_filter.rs` pasa de 33 a 34: una fila con `ResourceUsage` no nulo
  contiene `12.0 MiB`, `3.5%` y `2p` en modo normal y en `--plain`; las filas
  con uso cero conservan las cadenas exactas de los contratos anteriores.
- `picker_entries` sigue copiando evidencia y delegación; el nuevo campo de uso
  no cambia filtros ni orden.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all.ps1` en verde (`OK targets: 103`,
  `Failed targets: 0`).

## Verificación (Windows, 2026-11-30)

- PTY real con una sesión `cmd.exe` en ejecución: la fila del picker mostró
  `p:continuar · 12.9 MiB · 0.0% · 1p · cmd.exe /c echo RES…`, coherente con el
  título del panel (`12.9 MiB · 0% · 1p`).
- `Prefijo+d` desadjuntó. El daemon privado, la terminal y el directorio
  aislado bajo `target/` quedaron cerrados y borrados.

## Consecuencias

- `PickerEntry` y `AgentRow` conservan el mismo `ResourceUsage`; cualquier
  consumidor del picker puede mostrar el resumen sin consultar el daemon.
- El formato de recursos queda centralizado en `format_resources`; un cambio de
  unidades o etiquetas afecta título, detalle y picker a la vez.
- `0081` no reescribe `0066`: la evidencia sigue antes del comando; los
  recursos se suman al mismo encabezado y, si el overlay es angosto, se recorta
  el comando, no el dato.
