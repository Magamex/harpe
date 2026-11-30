# 0062 — Conservar el filtro al desadjuntar de una sesión

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `7cc1bc5`

## Contexto

Con `0061`, `harpe agents` puede filtrar por id, etiqueta, comando, `estado:`,
`flujo:` y `paso:`. Al pulsar `Enter` sobre una fila, `run_agents` sale del
sidebar y entra en `attach_view`; al volver con `Ctrl+Shift+Q`, el sidebar se
construye de cero. La consulta y la fila elegida se perdían: la persona tenía
que reescribir `estado:done` y volver a bajar hasta la sesión que estaba
mirando. Esto rompe el hilo justo en el momento en que se adjunta para decidir
algo y se vuelve para continuar.

Los dos datos ya están en el cliente. No hace falta persistirlos, tocar el
daemon ni guardar preferencias: sólo tienen que cruzar el viaje de ida y vuelta
entre `dashboard_screen` y `attach_view`.

## Decisión

1. **Memoria en proceso, no en disco.** `AgentFilterMemory` lleva el
   `AgentFilter` completo y un `selected_id: Option<String>`. Vive en la
   variable `filter_memory` de `run_agents`, no en `.harpe/`, no en el daemon y
   no en variables de entorno. Al terminar el proceso se olvida.
2. **El id se toma de la fila, no de la selección.** `filter_memory()` lee
   `self.rows.get(self.selected)` porque `selected()` devuelve `None` cuando la
   consulta oculta la fila activa. Así se conserva la fila aunque el marcador
   `?i/n` no tenga selección visible en ese instante.
3. **Restauración tras el primer poll.** `dashboard_screen` devuelve ahora
   `(DashboardExit, AgentFilterMemory)`. En la vuelta, `pending_restore` hace
   que `restore_filter` reaplique la consulta a las filas recién llegadas de
   `session.list` y vuelva a localizar la fila por id antes de recalcular la
   visibilidad. No se confía en el índice antiguo: un poll puede reordenar la
   lista.
4. **`Esc` sigue limpiando.** `filter_cancel()` vacía `query`, `visible` y
   `open`, así que la memoria que se guarda al salir es limpia. Reabrir con `/`
   empieza sin consulta, igual que en `0060`.
5. **Sin cambios de contrato externo.** Ni el protocolo, ni el daemon, ni los
   hooks, ni la configuración global, ni los archivos de proyecto cambian. No
   se añaden dependencias ni se llama a un modelo.

## Alcance explícito

- La memoria cubre sólo el par consulta + fila del sidebar. No conserva el
  scrollback del visor, el layout, el panel ni el estado del PTY.
- Si la sesión elegida desaparece mientras se está adjuntado, se recupera la
  consulta pero la selección queda donde `keep_selection_visible()` la deje:
  no se inventa una fila para sostener un id muerto.
- Salir con `q`/`Esc` del sidebar devuelve una memoria, pero `run_agents` termina
  el bucle; no hay efecto observable más allá de la salida.
- El marcador `?i/n`, el tope de 64 caracteres y los prefijos declarados siguen
  siendo los de `0060` y `0061`.

## Tests

- `agents_filter.rs` pasa de 11 a 14 contratos. Los nuevos cubren: id y consulta
  restaurados tras un poll que reordena las filas (`?1/2` con `estado:done`),
  un sidebar limpio restaurado sin filtro (misma fila por id), y una consulta
  cancelada con `Esc` que no deja nada que restaurar.
- Tests primero: los tres contratos fallaron antes de la implementación con
  `method not found in AgentDashboard` para `filter_memory` y `restore_filter`.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all.ps1` (`OK targets: 101`, `Failed targets: 0`)
  en verde.

## Verificación (Windows, 2026-11-30)

- PTY real con un daemon privado (`\\.\pipe\harpe-agents-restore`) y tres
  sesiones `cmd.exe`: `/` abrió la barra, `estado:done` mostró `?1/3`, `↓`
  pasó a `?2/3` y `Enter` adjuntó a `dos-codex`.
- Desadjunte comprobado con la persona al frente de la pestaña: al pulsar
  `Ctrl+Shift+Q` volvió el sidebar con `/estado:done` y la fila `dos-codex`.
  La CLI de Orca escribe bytes crudos en la PTY y no sintetiza modificadores de
  teclado, de modo que el ciclo no se pudo repetir por completo de forma
  automática; el tramo final queda cubierto por la observación humana y por los
  tres contratos de restauración.
- El daemon privado y la terminal de verificación quedaron cerrados; el
  directorio aislado bajo `target/` quedó borrado.

## Consecuencias

- `dashboard_screen` ya no devuelve sólo una acción: devuelve acción y memoria.
  Cualquier nueva vista que vuelva a entrar al sidebar debe decidir qué memoria
  cruza, en vez de reconstruir el estado desde cero.
- La regla de anclar por id se usa ahora en dos lugares: el poll de `0061` y la
  restauración de esta pieza. `restore_filter` es el único punto que reaplica
  la consulta después de una reconstrucción completa del dashboard.
