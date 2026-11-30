# 0052 — Modo copia en el mux

Fecha: 2026-11-29
Estado: implementado; verificado en PTY real; pendiente de revisión humana

## Contexto

La búsqueda (`0051` lleva el viewport a un resultado, pero no permite llevarse
el texto a otro sitio. Reenviar un `Ctrl+C` al PTY no sirve: los agentes lo
interpretan como interrupción. Hacía falta un modo donde el teclado pertenezca
a Harpe y la selección salga al portapapeles del sistema, sin tocar el daemon,
el protocolo ni la configuración global.

## Decisión

1. **Entrada y salida.** `Prefijo+v` (o `V`) abre el modo copia sobre el panel
   enfocado y cierra cualquier búsqueda abierta. El cursor empieza en la línea
   visible más antigua, columna 0. `Esc` cancela la selección si la hay y sólo
   sale en la segunda pulsación; `q` sale directo. `Ctrl+Shift+Q` sigue
   desadjuntando aunque el modo esté abierto.
2. **Movimiento vi, acotado.** `h/j/k/l` y flechas mueven una celda; `0` y `$`
   van a los bordes de la fila; `PageUp`/`PageDown` desplazan el historial y
   dejan el cursor en la línea más antigua o más nueva visible. Todo se fija a
   las líneas realmente retenidas y a las columnas del PTY. La rueda desplaza
   el historial de Harpe y mueve el cursor con él; nunca se reenvía al hijo.
3. **Selección.** `v` o espacio alternan el ancla; con ratón, el clic
   izquierdo fija el ancla y el arrastre mueve el extremo. El rango se
   normaliza en ambos sentidos. `y` o `Enter` copian; sin ancla se copia la
   fila completa bajo el cursor. Las celdas seleccionadas se resaltan con
   vídeo inverso en el buffer del frame; las líneas fuera del viewport y las
   columnas antes del desplazamiento horizontal no se dibujan.
4. **Extracción propia.** `Emulator::selected_text` devuelve una línea por fila
   de rejilla, omite el relleno de caracteres anchos, recorta espacios finales
   y corta en fronteras de línea para no partir UTF-8. Tope de 16 KiB por copia.
   `Emulator::line_text` expone una sola línea para diagnóstico y tests.
5. **Portapapeles del sistema, sin dependencias.** En Windows se invoca una
   sola vez `powershell.exe -EncodedCommand` con un programa fijo que lee
   bytes exactos de stdin y llama a `Set-Clipboard`; el texto nunca viaja en un
   argumento. En macOS se usa `pbcopy` y en Linux `wl-copy` o `xclip`. No se
   instalan paquetes, no se escribe ningún archivo y no se toca la configuración
   global. Descartado OSC 52: en el terminal usado para verificar, la secuencia
   no se acepta y su cola aparece como texto.
6. **Marcador de vista.** El título del panel dueño del modo lleva `copia`,
   `copia Nc` para una fila o `copia NL` para varias; la barra inferior muestra
   línea, columna, si hay selección y las teclas. El marcador se muestra también
   en `--plain`, igual que `?i/n` y `↕N`: describe la vista, no al agente. No
   contiene texto del panel, notas, rutas ni hashes.
7. **Sin estado persistente.** La selección vive en memoria mientras corre el
   mux. Cambiar de tab, workspace o panel dueño la descarta; reconectar empieza
   de cero. Sin daemon nuevo, protocolo, hooks, escritura en el repo ni llamada
   a modelo. La única salida es el portapapeles del usuario, que él pide
   explícitamente con `y`/`Enter`.

## Interfaz

```text
Prefijo+v          # entra en modo copia sobre el panel enfocado
h j k l / flechas  # mueve el cursor; 0 y $ van a los bordes
PageUp / PageDown  # desplaza el historial y sitúa el cursor
v o espacio        # empieza, termina o reanuda la selección
clic + arrastre    # selecciona con el ratón
rueda              # desplaza el historial de Harpe
y o Enter          # copia y sale; sin selección copia la fila
Esc                # cancela la selección; después sale
q                  # sale
copia / copia Nc / copia NL   # marcador acotado en el título
```

## Alcance explícito

- El visor de `harpe attach` no entra en este slice: el modo copia es del mux.
- No resalta coincidencias de búsqueda ni mezcla ambos modos: abrir uno cierra
  el otro.
- No guarda el portapapeles en `.harpe`, no registra historial de copias y no
  decide qué hacer con el texto copiado.
- No promete que el portapapeles sobreviva a una sesión remota: usa la
  herramienta disponible en la máquina donde corre el cliente.

## Tests

- `crates/harpe-emulator/tests/copy_text.rs`: 3 contratos — recorte de relleno
  y caracteres anchos, unión y límites de columnas, y tope de bytes.
- `crates/harpe-tui/tests/copy_mode.rs`: 6 contratos — prefijo sin robar atajos
  existentes, tabla de teclas vi con `Esc` en dos tiempos, normalización y
  límites del rango, marcador y estado acotados sin contenido, geometría de la
  selección con scrollback y viewport, y mapeo de ratón a línea lógica.

## Verificación (Windows, 2026-11-29)

- Tests primero: los contratos fallaron por símbolos ausentes antes de
  `TextRange`, `selected_text`, `CopyState` o `MuxAction::StartCopy`.
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
  -D warnings`, `target/verify-all.ps1` (`OK targets: 90`, `Failed targets: 0`)
  y `cargo build --release`: en verde.
- Sonda previa: OSC 52 no funciona en el terminal Orca usado (la cola base64
  aparece en pantalla y `Get-Clipboard` sigue con el valor anterior); por eso
  la copia usa la API del sistema. Se comprobó que el programa fijo de
  PowerShell conserva saltos de línea exactos.
- Comprobación interactiva en un daemon privado con 60 líneas emitidas después
  del attach, en un PTY de Orca:
  - `Prefijo+v` mostró `copia` en el título y `copia · línea 0 col 0 · v marca ·
    y copia · Esc sale` abajo;
  - `j x3`, `v` y `l x4` dieron `copia 5c` y `· marcado`; `y` puso `linea` en
    el portapapeles, que antes contenía `SIN_COPIA_8472`, y limpió el marcador;
  - `Prefijo+v`, `j x2`, `Enter` copió la fila completa `linea 6` sin ancla;
  - `Prefijo+v`, `PageUp` dejó `↕4`, `línea -4` y `MARCA0` en pantalla;
    `v`, `j x2`, `y` copió tres líneas (`MARCA0`, `linea 1`, `l`);
  - el primer `Esc` quitó `· marcado` y mantuvo el modo; el segundo lo cerró;
  - con `--plain` el marcador `copia` y la barra inferior siguieron visibles,
    sin icono de estado ni `p:...`.
- La tecla `v`, las flechas y la rueda no llegaron al PTY: el proceso hijo siguió
  emitiendo sólo las 60 líneas del guion. Terminales cerradas y daemon privado
  apagado; sin pushes.

## Consecuencias

- Un fragmento enterrado en el histórico se puede seleccionar y copiar sin
  salir del mux ni depender de que el agente acepte un atajo de copia.
- El título dice cuánto está marcado, pero el contenido copiado lo decide la
  persona con el teclado o el ratón.
- La copia es una vista: reconectar el mux la reinicia, igual que la rueda y la
  búsqueda.
