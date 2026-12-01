# 0087 — Candidato real y handoff a demanda

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `fa51528`

## Contexto

`0086` permitió delegar desde el picker, pero el plan congelaba un candidato
vacío: `0 archivos · 0 B`, hash de la lista vacía. Además, el modal de
confirmación ocultaba siempre el handoff; el operador no podía revisar qué
documento iba a recibir el panel. El worktree se creaba desde `HEAD`, así que
tampoco incluía los cambios sin commit que el hash representaba.

## Decisión

1. **El candidato sale del working tree.** `project_paths` usa
   `harpe_receipts::candidate_paths` (diff contra `HEAD` más archivos no
   rastreados) y descarta `.harpe/` y `.harpe-delegation.md`: la auditoría y el
   prompt de Harpe no son código del candidato. Un repo limpio devuelve una
   lista vacía y el plan sigue siendo exploratorio.
2. **El worktree recibe el candidato congelado.** `delegate::apply` copia cada
   path del working tree al worktree recién creado, sin commit: archivos
   modificados y no rastreados se copian, y una desaparición borra la copia
   checked-out. Los paths se validan dentro del repo; el worktree sigue naciendo
   de `HEAD` y el estado queda sin commitear, como el original.
3. **Los mismos paths planifican y aplican.** `PendingDelegate` guarda la lista
   congelada y `delegate_apply_request` la reutiliza. Si el candidato cambia
   entre plan y `apply`, la comprobación existente aborta antes de lanzar el
   panel.
4. **`v` muestra el handoff completo bajo demanda.** El modal `y/N` sigue
   mostrando sólo el resumen; `v` alterna una vista del prompt envuelto al ancho
   del modal, `j`/`k` o flechas desplazan, y `v` vuelve. `y` sigue creando y
   `n`/`Esc` vuelve al formulario. El título cambia a `Delegar · handoff` y el
   pie muestra `línea/total`. El cuerpo del prompt nunca aparece en la vista
   normal ni en la copia del resumen.
5. **Sin filtrar secretos ni estado.** La vista de handoff es el texto que ya
   viaja al agente, acotado por `delegate::plan`; no añade notas, tokens ni
   rutas de auditoría. El resumen sigue mostrando sólo el programa y
   `handoff oculto`.

## Alcance explícito

- La tarea sigue apuntando a su documento; no se extraen paths del Markdown de
  la tarea. Los paths vienen del diff/untracked del repo.
- No se hace commit ni stash: el worktree recibe archivos copiados, no una
  historia nueva.
- No hay selección manual de paths, worktree elegido, motivo automático,
  profundidad manual ni llamada a un modelo.
- No cambia el protocolo ni el daemon; `apply` sigue auditando los mismos
  archivos y bytes.

## Tests

- `picker_filter.rs` pasa de 43 a 44: el handoff se envuelve y se desplaza con
  `v`/`j`/`k`, y `n` vuelve al formulario.
- `delegation_handoff.rs` pasa de 3 a 4: el filtro de paths excluye `.harpe/`,
  `.harpe-delegation.md` y acepta rutas relativas normales.
- `harpe-delegate/tests/delegate.rs` añade un contrato: un README modificado y
  un archivo no rastreado llegan al worktree, sin commit ni cambio del estado
  original.
- `mux_run` verifica que el request de `apply` conserve los paths del plan.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all.ps1` en verde (`OK targets: 106`,
  `Failed targets: 0`).

## Verificación (Windows, 2026-11-30)

- PTY real con un repo git aislado: `README.md` modificado sin commit y
  `src/nuevo.txt` no rastreado. El plan mostró
  `candidato: f9831f5c · 2 archivos · 26 B`; `v` abrió el handoff (`1/17`) y
  tras `j` se leyeron `- README.md` y `- src/nuevo.txt`.
- `y` creó el worktree: dentro quedaron `README.md` con `cambio sin commit` y
  `src/nuevo.txt` con `nuevo`; el panel delegado imprimió `AGENT_LEN:654` y la
  auditoría registró el mismo candidato `f9831f5c…`.
- `harpe delegate remove --approve` retiró el worktree; el daemon, la terminal y
  el directorio aislado quedaron cerrados y borrados.

## Consecuencias

- El candidato que se muestra, se hashea y se copia es el mismo; ya no hay un
  worktree con `HEAD` y un hash de otra cosa.
- Un futuro commit automático o un stash para el worktree debe ser una decisión
  explícita, no un efecto colateral de esta copia.
- La vista `v` es la única puerta al cuerpo del handoff; cualquier export o
  copia del prompt debe pasar por una decisión nueva.
