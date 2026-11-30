# 0070 — Copiar id y comando desde el picker

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `904356e`

## Contexto

El picker muestra el id corto y el comando, pero para usar ese id en
`server attach`, `server close`, `delegate` o `server stats` había que
seleccionarlo a mano desde `harpe server list`. La barra lateral ya resuelve
esto con `y`/`c` (`0059`); el picker era la otra lista de sesiones y no tenía el
equivalente. El portapapeles y el recorte ya existían en `harpe-client`.

## Decisión

1. **`y` copia el id y `c` el comando.** Funcionan con la barra de filtro
   cerrada y el formulario de sesión cerrado, que es cuando la lista tiene el
   foco. Con la barra abierta `y`/`c` siguen siendo texto de consulta, igual
   que `j`/`k` en `0061`; dentro del formulario son parte del comando.
2. **Sólo la fila enfocada y visible.** El picker busca el cursor en
   `filter.visible()`; si el filtro no deja ninguna fila, no copia nada. El id
   completo se copia, no el id corto de la fila.
3. **El mismo recorte que la barra lateral.** Se reutiliza
   `harpe_client::help::agents_row_clipboard`: 512 caracteres, se elimina `ESC`
   y todo control salvo los saltos de línea que el detalle necesita. El picker
   no toca el portapapeles: devuelve `PickerInput::Copy(String)` y el mux
   escribe con el helper compartido. Un fallo del portapapeles deja un aviso
   acotado y no cierra el picker.
4. **La ayuda compartida lo nombra.** La tabla del mux queda en
   `en picker  / filtra (Y) · n nueva · y/c copian`, así que el overlay y
   `harpe keys --view mux` no divergen. Sin daemon, protocolo, hooks,
   configuración global, archivos nuevos ni llamada a modelo.

## Alcance explícito

- No se copian notas, rutas de archivos, tokens, hashes ni la evidencia
  (`rev:`, `a:`, `d:`); sólo el id y el comando de la fila.
- No hay copia mientras el filtro o el formulario están abiertos; sus letras
  son entrada de texto. Para copiar una fila filtrada hay que cerrar la barra
  con `Esc`; la selección vuelve al inicio, como en la barra lateral.
- `--plain` conserva la copia: el id y el comando se ven aunque el estado y la
  evidencia estén ocultos.
- El portapapeles sigue siendo del sistema; no se escribe ningún archivo y no
  se guarda historial.

## Tests

- `picker_filter.rs` pasa de 18 a 21 contratos: `y`/`c` copian id y comando de
  la fila enfocada, `y`/`c` son texto con la barra abierta, y no hay copia con
  cero filas visibles mientras el payload elimina `ESC` y se limita a 512
  caracteres.
- `help_overlay.rs` y `keys_cli.rs` comprueban `y/c copian` en la tabla común.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all.ps1` en verde (`OK targets: 103`,
  `Failed targets: 0`).

## Verificación (Windows, 2026-11-30)

- PTY real con un daemon privado y una sesión `cmd.exe` con un comando
  distintivo. Con el picker abierto, `y` dejó en el portapapeles el id completo
  (coincidencia exacta) y `c` el comando completo
  `cmd.exe /c echo COPYTARGET & ping -n 900 127.0.0.1 >nul`; la barra superior
  mostró `copiado`.
- Después de abrir `/`, teclear `y` produjo la consulta `/y` y **no** cambió el
  portapapeles, que siguió con el comando anterior.
- `Prefijo+d` desadjuntó. El daemon privado, la terminal de verificación y el
  directorio aislado bajo `target/` quedaron cerrados y borrados.

## Consecuencias

- `PickerInput::Copy(String)` mantiene el picker puro; cualquier otro cliente
  del picker decide si escribe el portapapeles o sólo muestra el texto.
- `focused_entry` es el único punto que resuelve la fila copiada; respeta la
  visibilidad y no puede alcanzar una fila escondida.
- `0070` no reescribe `0059`: la barra lateral conserva su detalle y su
  formato; ambas superficies comparten el mismo recorte.
