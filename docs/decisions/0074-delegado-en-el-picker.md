# 0074 — Marcar paneles delegados en el picker

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `2411391`

## Contexto

El picker adjunta paneles delegados cuando el mux recibió su token, pero la fila
no lo decía. El título del panel sí muestra `[ajeno]`/`[delegado]`, y `0073`
rechaza cerrarlos; sin el marcador, el operador sólo descubría la condición al
intentar `x` o al mirar el panel de fondo. La información ya estaba en
`SessionInfo.delegated`; no hacía falta consultar tokens ni archivos.

## Decisión

1. **La fila lleva `[delegado]`.** `PickerEntry` gana un booleano `delegated`
   que `picker_entries` copia de `SessionInfo`. `body_line` añade el texto
   después de la evidencia y antes del comando.
2. **También en `--plain`.** Es un hecho de permisos, no estado de agente: el
   título del panel conserva la marca en modo tmux puro y la fila del picker
   también. `--plain` sigue ocultando icono y evidencia, no la delegación.
3. **Sin tokens nuevos ni cambios de confianza.** El marcador no revela el
   token, no habilita el panel y no sustituye el `y/N` de `0029`; `x` sigue
   rechazando el cierre delegado con su aviso. La fila se construye sólo con
   `delegated`.
4. **Sin daemon ni protocolo.** `session.list` ya exponía el flag; no se añaden
   teclas, archivos, hooks ni configuración global.

## Alcance explícito

- El marcador no distingue «delegado con token» de «delegado sin token»: las
  filas sin token se omiten antes de llegar al picker.
- No se muestra el motivo, el worktree, el candidato ni la tarea; sólo la
  condición de delegación.
- Copiar con `y`/`c` sigue copiando id/comando, no el marcador; filtrar por
  `[delegado]` no es un prefijo declarado y queda como texto literal.
- `--severity`, el orden por aviso, el scroll y el cierre no cambian.

## Tests

- `picker_filter.rs` pasa de 26 a 27 contratos: una fila delegada conserva
  `[delegado]` con y sin `--plain`, mientras una humana no lo lleva.
- El contrato de `picker_entries` en `mux_run` comprueba que el panel con token
  queda marcado `delegated` y el humano no.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all.ps1` en verde (`OK targets: 103`,
  `Failed targets: 0`).

## Verificación (Windows, 2026-11-30)

- El panel delegado ya se ejercitó en PTY durante `0073` (creado con
  `server delegate` y su token, marcado `[ajeno]` en el título). Esta pieza no
  repite el montaje del worktree: el marcador de la fila y la fuente
  `delegated` están cubiertos por los contratos de `picker_filter` y
  `picker_entries`, y el renderizador usa `body_line` como única composición.
- El daemon privado, las terminales y los directorios aislados de `0073`
  quedaron cerrados y borrados; el árbol quedó limpio.

## Consecuencias

- Cualquier fila nueva del picker debe copiar `delegated` al construirla; el
  test de `picker_entries` lo vigila.
- `body_line` sigue siendo el único lugar que compone la fila; el marcador no
  se añade en el bucle de dibujo.
- `0074` no reescribe `0073`: el cierre delegado sigue rechazándose; ahora se
  ve antes de intentarlo.
