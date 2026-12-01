# 0078 — Cwd editable en el formulario de sesión nueva

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `40598d2`

## Contexto

`0069` hizo que el mux enviara su propio cwd al crear una sesión, pero el
formulario de `0068` no permitía elegir otro: la única forma de arrancar un
agente en otra carpeta era `harpe server new --cwd`. El formulario tenía un solo
campo y el aviso decía de dónde salía el directorio; faltaba controlarlo sin
salir del mux.

## Decisión

1. **Dos campos con `Tab`.** El formulario pasa a tener `comando` y `cwd`;
   `Tab`/`BackTab` alternan el campo activo, que se pinta en amarillo. `Enter`
   crea desde cualquier campo y `Esc` vuelve a la lista.
2. **Cwd vacío significa el cwd del mux.** El campo nace vacío y el aviso
   `cwd vacío = cwd de este mux` lo explica; así el caso normal no obliga a
   teclear una ruta. Una ruta absoluta se envía tal cual; una relativa se
   resuelve contra el cwd del mux antes de mandarla al daemon.
3. **Se conservan los límites.** El comando mantiene 400 caracteres y el cwd
   tiene su propio tope de 260; las dos entradas filtran controles y el
   portapapeles sólo agrega caracteres imprimibles. El parser de comillas no
   cambia.
4. **El contrato del daemon no cambia.** `NewSessionRequest { command, cwd }`
   viaja del picker al mux; el mux sigue enviando el campo opcional `cwd` de
   `0069` (`session.create`). Si el cwd del mux no se puede leer, el campo vacío
   cae al directorio del daemon como antes.

## Alcance explícito

- No se añade shell, variables de entorno, usuario ni worktree al formulario;
  sólo el directorio de trabajo del hijo.
- No hay autocompletado ni historial de rutas; el campo es texto acotado.
- La ruta relativa se resuelve contra el mux, no contra el daemon. Una ruta
  inválida hace fallar el spawn y deja el formulario abierto con el aviso.
- `--plain` también permite editar el cwd: el formulario es una acción, no
  estado de agente.

## Tests

- `picker_filter.rs` pasa de 31 a 32 contratos: `Tab` mueve al campo `cwd` y
  `Enter` devuelve comando y ruta; el formulario acota ambos campos y
  previsualiza la cola de cada uno.
- El contrato de `n` se actualiza a `NewSessionRequest` con cwd vacío.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all.ps1` en verde (`OK targets: 103`,
  `Failed targets: 0`).

## Verificación (Windows, 2026-11-30)

- PTY real con el daemon en `daemon-cwd` y el mux en `repo-mux`; se creó una
  carpeta `other`. En el picker: `n`, `cmd.exe /c cd`, `Tab`, ruta absoluta a
  `other`, `Enter`. El panel nuevo mostró `other`, no el cwd del mux ni el del
  daemon.
- La cuña de Orca elimina las barras invertidas de `--text`, así que la ruta se
  tecleó con barras normales; Windows la resolvió igual y el panel mostró la
  ruta con separadores nativos.
- `Prefijo+d` desadjuntó. El daemon privado, la terminal y el directorio
  aislado bajo `target/` quedaron cerrados y borrados.

## Consecuencias

- `NewSessionForm` ahora agrupa comando, cwd y campo activo; el renderizador
  dibuja dos líneas y coloca el cursor en la activa.
- `PickerInput::Create` lleva `NewSessionRequest`, no un string; cualquier
  consumidor nuevo debe resolver la ruta igual que el mux.
- `0078` no reescribe `0069`: el protocolo y el default del mux siguen igual;
  sólo se expone la elección en el formulario.
