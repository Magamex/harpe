# 0032 — Flujo propio, slice 18: paso en la barra lateral

Fecha: 2026-11-27
Estado: implementado; pendiente de revisión humana

## Contexto

`0031` convirtió el estado derivado en un único paso válido, pero sólo lo
exponía como comando `harpe workflow next`. La persona que supervisa agentes no
está mirando la CLI: está en `harpe agents` o en `harpe mux`, donde ya se
muestran `flujo: <estado> (<regla>)`, el icono del detector y el perfil del
panel. Sin el paso ahí, `0031` seguía siendo una respuesta que había que ir a
buscar. Este slice lo coloca en esos dos sitios, sin ejecutarlo.

## Decisión

1. **El paso viaja con la fila, no se deriva dos veces.** `AgentRow` incorpora
   `step: NextKind`. `replace_rows` llama una sola vez a `next(&inputs)` y de ese
   mismo resultado salen `workflow`, `workflow_rule` y `step`. El estado y el
   paso nunca pueden discrep porque comparten la misma observación.
2. **El detalle de `harpe agents` lo nombra.** Tras `flujo: ...` se añade
   `paso: <etiqueta>`. Cuando el paso es `decidir` o `entregar` se sufija
   `(decisión humana)`, usando `NextKind::is_human()`; `verificar` y
   `continuar` no llevan esa marca. La fila compacta no cambia: el paso se lee
   en el detalle del panel seleccionado.
3. **El título del mux lo añade al final.** La forma es
   `f:<perfil> <bytes> p:<paso>`. `p:` es corto, no se confunde con el estado
   del detector y desaparece en `--plain` junto con el icono: el modo tmux puro
   sigue sin recibir estado de agente.
4. **El perfil por panel decide el paso.** `steps_for` lee `tasks/` y
   `receipts/` una vez por sondeo de estado (1 s) y aplica `step_for`, que
   filtra la evidencia con el `FlowPlan` de cada panel y conserva el estado del
   PTY. Un panel `off` ve `p:continuar` aunque haya una decisión pendiente; ese
   mismo aviso sigue llegando por el detector.
5. **Sin ejecución ni persistencia.** `step_marker` y `AgentRow::step` son
   puramente descriptivos. No hay tecla nueva, ni comando que se dispare, ni
   archivo que se escriba. La sugerencia de `command` sigue siendo texto para
   la persona.
6. **Sin cambios de alcance.** No hay daemon, protocolo, hooks, configuración
   global ni llamada a modelo. `harpe workflow next` sigue siendo la misma
   derivación de `0031`; aquí sólo se reutiliza en la interfaz.

## Interfaz

Detalle de `harpe agents`:

```
flujo: verificando (verifying)
paso: verificar
...
flujo: necesita decisión (decision_pending)
paso: decidir (decisión humana)
```

Título de un panel del mux:

```
 > opencode ! · tiled · 120x40 24.0 MiB · 3% · 2p f:equilibrado 0 B p:continuar
```

Con `--plain` desaparecen `!` y `p:...`; con `Prefijo+f` en `off`, el paso baja
a `p:continuar` sin tocar el perfil de los demás paneles.

## Alcance explícito

- `NextKind::is_human()` es la única fuente de la marca «decisión humana»; la
  CLI (`0031`) y el sidebar usan el mismo predicado.
- Los bytes del flow en el título siguen siendo los de `0030`/`0024`; el paso no
  cambia el costo ni lo estima en tokens ni tiempo.
- Si `profile.json` no se puede leer, el mux cae al perfil equilibrado por panel
  para derivar el paso, igual que hacía con `flow_label`; el error sigue
  avisándose en una notificación.
- El paso se recalcula en cada sondeo de estado, no se guarda en el archivo de
  perfil ni se publica en `session.list`.

## Tests

- `crates/harpe-workflow/tests/next.rs`: 6 tests, con el nuevo contrato de que
  sólo `decide` y `deliver` son humanos.
- `crates/harpe-tui/tests/agents_dashboard.rs`: 15 tests, con tres nuevos: el
  paso se muestra en el detalle, la marca humana aparece y un panel `off`
  obtiene `continuar`.
- `crates/harpe-tui/tests/workflow_observe.rs`: 3 tests, con `step_for` respeta
  el perfil del panel.
- `crates/harpe-tui/tests/plain_mode.rs`: 5 tests, con `step_marker` oculto en
  `--plain` y sin paso cuando no hay observación.

## Verificación (Windows, 2026-11-27)

- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
  -D warnings`, `cargo test --workspace -j 1` y `cargo build --release`: en
  verde, con `CARGO_TARGET_DIR` aislado.
- `scripts/sidebar-step-check.ps1`: 19 checks de extremo a extremo en verde.
  Comprueba que `state` y `next` comparten estado y regla en los cuatro casos,
  que el paso nunca es automático, que el perfil por panel lo degrada a
  `continuar` y que nada se escribe. El render se cubre con `TestBackend`.
- Regresiones verdes: `workflow-next-check.ps1`, `workflow-check.ps1` y
  `delegation-value-check.ps1`. `git diff --check`: sin errores. No se hizo
  ninguna llamada a modelo ni se lanzó un panel.

## Consecuencias

- La persona ve en el mismo sitio el estado, el motivo y la única acción
  válida, sin cambiar de ventana ni interpretar la regla.
- El siguiente paso es la revisión humana de este slice y, si se aprueba, el
  commit local.
