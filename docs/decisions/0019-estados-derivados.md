# 0019 — Flujo propio, slice 5: estados derivados de archivos

Fecha: 2026-11-26
Estado: implementado; verificado y commiteado en `d9c39a7`

## Contexto

La sección 5.3 del documento base pide «cuatro estados propios para la barra
lateral: trabajando, verificando, listo y necesita decisión. Se derivan de
archivos y del estado del PTY, con las transiciones declaradas en un esquema y
cubiertas por tests. Un cambio a "necesita decisión" dispara notificación». La
5.2 añade que el motor, no el modelo, decide el estado, y la 5.5 vuelve a poner
los estados entre las tres piezas iniciales.

Los slices 0015–0018 cerraron memoria, inyección, tareas y recibos. Este slice
conecta esos archivos con la barra lateral sin meter un modelo en el medio.

## Decisión

1. **Cuatro estados propios, separados del detector.** `harpe-workflow` define
   `Working`, `Verifying`, `Ready` y `NeedsDecision`, mostrados como
   `trabajando`, `verificando`, `listo` y `necesita decisión`. No reemplazan a
   los siete estados de `harpe-detector`: el detector sigue siendo la verdad del
   PTY y el flujo es una capa encima, visible en el detalle de `harpe agents`.
2. **El esquema manda.** `TRANSITIONS` es una tabla ordenada de reglas con id,
   condición y estado destino; `derive` devuelve la primera que coincide y
   termina con una regla incondicional `working`, así que la función es total.
   El orden fija la prioridad: permiso > petición explícita > recibo fallido >
   evidencia de listo > evidencia de verificando > trabajando. Los tests
   comprueban cada transición, la prioridad y que la tabla cubre los cuatro
   estados. El modelo no propone el próximo paso.
3. **Entradas observables, sin heurísticas nuevas.** `WorkflowInputs` contiene
   el `agent_state` del detector, `open_tasks` (documentos con `## Pendiente`
   no vacío), `decision_pending` (una línea literal `decisión:` o `decision:`
   dentro de esa sección) y `latest_receipt_verdict`. `harpe-tui::workflow::
   observe` lee `.harpe/tasks` y `.harpe/receipts` con los stores existentes.
   Un directorio ausente significa «sin evidencia», no un error: el motor cae a
   `trabajando`.
4. **La notificación sigue siendo por flanco.** `AgentRow::blocked()` es verdad
   cuando el detector pide decisión *o* cuando el flujo está en
   `NeedsDecision`. Se reutiliza el `HashSet` de ids ya notificados, así que un
   archivo que pide decisión avisa una sola vez hasta que deja de pedirla. El
   detalle muestra `flujo: <estado> (<regla>)` y `needs decision: yes/no` con el
   mismo criterio. `harpe mux --plain` sigue sin mostrar estados.
5. **Diagnóstico de solo lectura.** `harpe workflow state --dir <raíz>` imprime
   JSON con el estado, la regla y las observaciones. No escribe archivos: el
   check de extremo a extremo compara el árbol de archivos antes y después. El
   mismo `--workflow-dir` de `harpe agents` permite apuntar a otra raíz o a una
   vacía, que equivale a apagar la pieza.
6. **Sin daemon, sin protocolo, sin hooks.** La observación ocurre en el
   cliente TUI con el snapshot que ya trae `session.list`; no hay campos nuevos
   en `SessionInfo`, ni escritura de `AGENTS.md`, ni configuración global.

### Ajuste al slice 0018

`ReceiptStore::list` ordenaba por id. Como el id termina en un sufijo aleatorio,
varios recibos escritos el mismo día quedaban en orden arbitrario y el
«último recibo» podía ser cualquiera. Ahora se ordena por fecha de modificación
del archivo y se desempata por id; hay un contrato nuevo que fija las fechas con
`File::set_times` sin dependencias adicionales. El formato del recibo no cambia.

## Interfaz

```powershell
harpe agents --workflow-dir .harpe
harpe workflow state
harpe workflow state --dir otra/raiz
```

## Alcance explícito

- No hay riesgo calculado con reglas editables, lentes, revisores ni niveles en
  este slice; se cubrieron después en `0025`. El riesgo de la tarea vive en
  `harpe tasks` (0017).
- El estado no se inyecta en el prompt del agente; el motor decide qué muestra
  la terminal, no qué ejecuta el modelo.
- No hay benchmark de tokens ni comparación con/sin flujo: eso es medición, no
  evidencia de estado.
- No hay dependencias nuevas. `harpe-workflow` sólo usa `std`.

## Tests

- `crates/harpe-workflow/src/lib.rs`: 1 test unitario (ids de reglas únicos).
- `crates/harpe-workflow/tests/workflow.rs`: 9 contratos (nombres, cobertura del
  esquema, fallback, evidencia, permiso, petición explícita, recibo fallido,
  `sin checks` y regla individual).
- `crates/harpe-tui/src/workflow.rs`: 2 tests unitarios (marcadores explícitos y
  directorio ausente).
- `crates/harpe-tui/tests/workflow_observe.rs`: 2 contratos de observación de
  archivos reales escritos por `harpe tasks` y `harpe receipts`.
- `crates/harpe-tui/tests/agents_dashboard.rs`: 2 contratos nuevos (notificación
  por flanco desde archivos y detalle con estado/regla).
- `crates/harpe-receipts/tests/receipts.rs`: 1 contrato nuevo para el orden por
  fecha de escritura.
- `scripts/workflow-check.ps1`: 20 checks de extremo a extremo con el binario
  release: sin archivos, recibo que pasa, tarea con pendiente, edición manual
  de una decisión, cierre de la tarea, recibo que falla, estado de solo lectura
  y ayudas.
- `cargo test --workspace -j 1`: 186 passed, 0 failed (39 suites).
- `cargo fmt --all -- --check`: limpio.
- `cargo clippy --workspace --all-targets -- -D warnings`: exit 0 (sólo los dos
  warnings preexistentes del manifest).
- `workflow-check.ps1`: `WORKFLOW CHECK OK`. También en verde:
  `receipts-check.ps1`, `tasks-check.ps1`, `memory-check.ps1`,
  `memory-inject-check.ps1` y `smoke.ps1`.

## Verificación (Windows, 2026-11-26)

- `CARGO_TARGET_DIR` aislado en
  `C:\Users\mange\AppData\Local\Temp\opencode\harpe-verify-target-18`. El
  directorio 17 tenía un exe de test bloqueado por el sistema; no se tocó
  `target/release`, no se cerraron ventanas ni se reinició el daemon del pipe
  por defecto.
- Verificado y commiteado en `d9c39a7`.

## Consecuencias

- La pieza es ignorable: sin `.harpe/tasks` ni `.harpe/receipts`, el sidebar
  muestra `flujo: trabajando (working)` y no notifica nada nuevo.
- Las ediciones a mano en Markdown cambian el estado sin índice ni comando,
  igual que los slices anteriores.
- Las piezas siguientes cubrieron instrucciones, skills, revisión por niveles y
  delegación (`0020`, `0022`, `0025` y `0027`).
