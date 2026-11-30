# 0068 — Crear una sesión desde el picker del mux

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `6d5af47`

## Contexto

El picker ya filtraba, mostraba evidencia y ordenaba por aviso, pero sólo podía
elegir sesiones que ya existían. Para lanzar un agente nuevo había que salir del
mux y ejecutar `harpe server new -- ...` desde otra terminal. El daemon ya
exponía `session.create` con `{ command, cols, rows }`; no hacía falta un
protocolo nuevo, sólo una forma acotada de escribir el comando desde el picker.

## Decisión

1. **`n` abre un formulario acotado.** Con la barra de filtro cerrada, `n`
   abre un formulario de 400 caracteres como máximo; `Esc` lo cierra y deja el
   picker abierto, un segundo `Esc` cancela el picker. Con la barra abierta `n`
   sigue siendo texto de consulta. El formulario muestra el comando y conserva
   el cursor al final; un comando largo se recorta por delante con `…`.
2. **El comando se parte sin shell.** `split_command_line` agrupa con comillas
   dobles, conserva las barras invertidas literales (rutas de Windows), trata
   las comillas simples como caracteres normales y no expande variables ni
   ejecuta nada. Un comando vacío, un programa vacío o comillas sin cerrar son
   errores accionables; no hay reintentos automáticos.
3. **`session.create` y nada más.** `Enter` envía `{ command, cols, rows }` al
   daemon con el tamaño del mux. La respuesta es el `SessionInfo` de la sesión
   nueva: se inserta en `infos`/`states`, se cierra el picker y
   - en `NewTab`, se crea un tab con esa sesión;
   - en `AddToTab`, se agrega al tab activo.
   Después se reengancha el tab activo. La sesión es humana, sin token ni
   delegación; el formulario y `Enter` son la confirmación explícita, no hay un
   segundo `y/N`.
4. **Errores sin perder lo escrito.** Si el daemon rechaza el comando, o el
   parser falla, se muestra un aviso acotado y el formulario sigue abierto con
   el texto para corregirlo. No se crea nada a medias y no se reintenta solo.
5. **Sin estado nuevo en el título.** `--plain` también puede crear sesiones:
   el formulario es una acción de cliente, no un dato de agente. La línea de
   ayuda compartida pasa a `en picker  / filtra (Y) · n nueva sesión`, así que
   el overlay y `harpe keys --view mux` no divergen. El resto de la sesión
   nueva aparece en el siguiente poll como cualquier otra.

## Alcance explícito

- No se puede elegir cwd, entorno, usuario ni worktree desde el formulario. El
  comando corre en el cwd del daemon, igual que `harpe server new`; el
  formulario lo dice.
- No hay shell, pipes, redirecciones interpretadas por Harpe ni sustitución de
  variables. `cmd.exe /c "..."` funciona porque el comando se pasa como argv al
  programa elegido, no porque Harpe interprete la línea.
- No se añade cierre, edición ni matanza de sesiones; `[x] cerrar` sigue
  cerrando tabs, no procesos.
- El filtro de `0065`, la evidencia de `0066` y el orden de `0067` no cambian.
  El formulario se abre sólo con la barra cerrada para no robar `n` al texto.
- Pegar texto con el formulario abierto agrega sólo caracteres imprimibles;
  los clics no seleccionan filas ocultas mientras el formulario está abierto.

## Tests

- `new_session_command.rs` nace con 5 contratos: separación simple, comillas
  dobles con barras de Windows, comillas simples literales, vacío/comillas sin
  cerrar y programa vacío entre comillas.
- `picker_filter.rs` pasa de 14 a 18 contratos: `n` abre el formulario y Enter
  devuelve el comando, `Esc` cierra sólo el formulario, `n` es texto con la
  barra abierta y el formulario acota la entrada y previsualiza la cola.
- `help_overlay.rs` y `keys_cli.rs` comprueban la línea `nueva sesión` en la
  tabla común.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all.ps1` en verde (`OK targets: 103`,
  `Failed targets: 0`).

## Verificación (Windows, 2026-11-30)

- PTY real con un daemon privado en un repositorio temporal y dos sesiones
  `cmd.exe`. `Prefijo+c`, `n`, `cmd.exe /c ping -n 900 127.0.0.1`, `Enter`:
  apareció `*2 tab2`, el panel nuevo mostró la salida de `ping` y
  `session.list` pasó de 2 a 3 sesiones.
- `Prefijo+a`, `n`, `cmd.exe /c ping -n 900 127.0.0.2`, `Enter`: el tab activo
  pasó a dos paneles y `session.list` a 4 sesiones. El formulario vacío mostró
  `comando vacío` y siguió abierto; `Esc` cerró el formulario y el segundo `Esc`
  el picker. `Prefijo+d` desadjuntó.
- La cuña de Orca no puede inyectar una comilla doble literal en `--text` (su
  parser la consume), así que la agrupación con comillas se verificó en los
  contratos de `new_session_command`; el resto del camino se ejercitó en PTY.
- El daemon privado, la terminal de verificación y el directorio aislado bajo
  `target/` quedaron cerrados y borrados.

## Consecuencias

- `PickerInput::Create(String)` es el único puente entre el formulario y el
  daemon; `Picker` sigue sin hablar con el pipe ni ejecutar procesos.
- `command::split_command_line` es deliberadamente pequeño. Si mañana se
  necesita cwd, entorno o shell, debe ser un parámetro declarado y probado, no
  una relajación del parser.
- El cwd del daemon queda como limitación conocida de `session.create`; un
  agente lanzado desde un daemon iniciado en otro directorio correrá allí. La
  interfaz lo advierte y no inventa un cwd.
- `0068` no reescribe `0065`–`0067`: el formulario se apoya en el picker
  existente y no cambia su filtro, evidencia ni orden.
