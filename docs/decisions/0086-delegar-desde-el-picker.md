# 0086 — Delegar desde el picker

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `e6ef0e1`

## Contexto

`harpe delegate` planifica y aplica worktrees, y `session.delegate` lanza un
panel aislado con token, pero el picker sólo listaba sesiones y creaba sesiones
humanas. Para delegar había que salir al CLI, recordar el motivo, el handoff y
el token. El flujo quedaba roto justo en la interfaz que ya concentra la
selección de sesiones.

## Decisión

1. **`D` abre un formulario acotado.** Sobre la fila enfocada, `D` abre
   `comando` (sembrado con el comando de esa sesión), `motivo` (por defecto
   `explorar`) y `tarea` (opcional). Límites: 400/20/80 caracteres. `Tab` y
   `BackTab` cambian de campo, `Enter` planifica y `Esc` vuelve sin escribir.
   Con la barra de filtro abierta, `D` es texto de consulta.
2. **Planificar no escribe.** `Enter` construye
   `delegate::plan` con el repo del mux, `.harpe` como directorio, motivo
   explícito, tarea opcional, sin paths y worktree fuera del repo. Si el plan
   falla o el destino ya existe, el formulario sigue abierto con un aviso.
3. **Confirmación `y/N` sin filtrar el handoff.** El modal muestra motivo,
   tarea, worktree, candidato corto, archivos, bytes, el programa y el primer
   aviso. Nunca muestra el cuerpo del handoff, el token ni la ruta completa del
   prompt; `n`/`Esc` vuelve al formulario con los valores editados.
4. **`y` aplica y lanza.** `delegate::apply --approve` crea el worktree, el
   prompt y la línea de auditoría; después se comprueba que el candidato no
   cambió y se llama a `session.delegate` con el panel enfocado como padre, el
   token del padre si era delegado, el comando con el handoff inyectado y
   `approve: true`. El token nuevo queda sólo en memoria, se refresca
   `session.list` y el panel se agrega como tab o al tab activo.
5. **Un solo inyector de handoff.** OpenCode recibe o extiende `--prompt`; los
   demás comandos usan `@harpe-delegation@`. `inject_prompt_with` en
   `harpe-memory` permite un placeholder distinto del de memoria, así que un
   `@harpe-memory@` nunca se sustituye por accidente. `opencode run` se rechaza.
6. **El daemon sigue siendo la autoridad.** Vuelve a validar motivo, candidato,
   handoff, worktree, guardarraíles y los límites de profundidad y paneles
   (2/2). El formulario no puede elevar esos límites. Si el refresco de
   `session.list` falla, una entrada sintética mantiene el panel alcanzable.
7. **`--plain` conserva `D`.** Es una acción explícita de sesión, como `n`, no
   estado del detector; el panel delegado sigue marcado `[ajeno]` y la primera
   tecla pide `y/N` aunque se haya creado desde el mux.

## Alcance explícito

- El candidato se congela con paths vacíos: este slice delega para explorar o
  verificar con un motivo declarado, no selecciona archivos del diff.
- No hay motivo automático, selección de worktree, profundidad manual, memoria
  inyectada en el panel delegado ni llamada a un modelo.
- No se toca la configuración global, los hooks ni el protocolo; la auditoría y
  el prompt son los mismos archivos de `0027`/`0028`.
- La confirmación no promete atomicidad: si `apply` tiene éxito y el daemon
  falla, el worktree queda creado y el aviso lo nombra para que la persona lo
  retire con `harpe delegate remove`.

## Tests

- `picker_filter.rs` pasa de 38 a 43: `D` siembra el comando y el motivo, `Tab`
  recorre los campos, `Enter` devuelve el request, `y/N` confirma o vuelve al
  formulario, `D` es texto con el filtro abierto y el resumen nunca copia el
  handoff.
- `delegation_handoff.rs` nace con 3 contratos: placeholder genérico, OpenCode
  con `--prompt` y `run` rechazado, y ausencia de placeholder como error.
- `mux_run` añade 2 contratos para normalizar motivo/tarea y reutilizar el
  worktree planificado. `harpe-memory` añade un contrato para el placeholder
  propio.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all.ps1` en verde (`OK targets: 106`,
  `Failed targets: 0`).

## Verificación (Windows, 2026-11-30)

- PTY real con un repo git aislado bajo `target/`, un pipe privado y una sesión
  OpenCode como padre. `Prefijo+c`, `D`, `Enter` mostraron
  `motivo: explorar`, worktree, candidato corto, `0 archivos · 0 B` y
  `comando: opencode · handoff oculto`; `y` creó el worktree, auditó `apply` y
  `launch`, abrió `tab2` con el panel `[ajeno]` y guardó el token en memoria.
- `session.list` mostró el comando delegado con `--prompt` y el handoff, sin
  token; la primera tecla en el panel abrió `panel ajeno ... y/N`, confirmando
  que el token llegó al mux. `harpe delegate remove --approve` retiró el
  worktree y el directorio aislado quedó borrado.
- `Prefijo+d` desadjuntó. El daemon privado y la terminal quedaron cerrados; no
  se tocó la configuración global ni el repo principal.

## Consecuencias

- El picker ya puede iniciar el flujo completo de delegación sin salir del mux;
  el CLI sigue siendo la vía para paths, worktrees elegidos y remociones.
- `D` y `@harpe-delegation@` son contratos nuevos del cliente; cualquier agente
  nuevo debe respetar el placeholder o ser OpenCode.
- El siguiente paso natural es elegir el candidato desde el diff o una tarea y
  mostrar el handoff completo bajo demanda, no ampliar este modal en silencio.
