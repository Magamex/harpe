# 0031 — Flujo propio, slice 17: próximo paso determinista

Fecha: 2026-11-27
Estado: implementado; pendiente de revisión humana

## Contexto

La sección 5.1 del documento base dice que el motor, no el modelo, debe decir
cuál es el próximo paso válido. Hasta ahora `harpe workflow state` ya derivaba
uno de cuatro estados desde archivos y desde el PTY (`0019`), pero la persona o
el agente tenía que interpretar ese estado. `harpe delegate`, `harpe review` y
`harpe receipts` ofrecían acciones sueltas, sin una tabla que dijera cuál
corresponde ahora. Este slice convierte el estado en **una sola acción
declarada**, sin ejecutarla.

## Decisión

1. **Una tabla declarada y total.** `NEXT_ACTIONS` tiene exactamente una fila
   por estado: `necesita decisión → decidir`, `verificando → verificar`, `listo
   → entregar` y `trabajando → continuar`. No hay condición nueva ni heurística
   oculta: se reutiliza `derive` de `0019`, incluido su orden de prioridad.
2. **El paso es datos, no una orden ejecutada.** Cada fila trae una etiqueta en
   español y un comando sugerido de sólo lectura (`harpe agents`, `harpe review
   plan`, `git status --short`, `harpe tasks list`). El campo `automatic` es
   siempre `false`: este motor nombra el paso, nunca lo lanza.
3. **Dos pasos son decisiones humanas.** `decidir` y `entregar` llevan
   `human_decision: true`. No se resuelve un permiso, no se aprueba un cambio y
   no se commitea desde aquí. `verificar` y `continuar` son acciones que un
   agente podría ejecutar, pero tampoco se disparan solas.
4. **Prompt acotado y sin contenido de confianza.** El prompt tiene un máximo de
   600 caracteres. Sólo incluye el estado, el número de tareas abiertas y un
   veredicto de recibo filtrado como token seguro (24 caracteres, sin signos).
   Un texto raro o con forma de secreto se reporta como «no legible», nunca se
   copia. El prompt marca el contenido del repo y de las tareas como dato, no
   como instrucción.
5. **Respeta el perfil por panel.** `harpe workflow next --panel <id>` usa el
   mismo `FlowPlan` que `workflow state`: un panel `off` o `minimo` ignora la
   evidencia de archivos y obtiene el paso por la regla total `working`. No se
   introduce una pieza nueva configurable.
6. **Sin cambios de alcance.** No hay daemon, protocolo, hooks, configuración
   global, escritura ni llamada a modelo. La revisión lateral se observa igual
   que en `state` y se reporta como dato adicional, nunca como disparador.

## Interfaz

```powershell
harpe workflow next
harpe workflow next --panel <id> --repo <ruta>
```

Salida acotada:

```json
{
  "schema": "harpe-workflow-next/v1",
  "state": "verificando",
  "rule": "verifying",
  "kind": "verify",
  "label": "verificar",
  "command": "harpe review plan",
  "prompt": "Único paso válido: verificar (verificar). ...",
  "automatic": false,
  "human_decision": false,
  "profile": "equilibrado",
  "inputs": {
    "agent_state": "",
    "open_tasks": 1,
    "decision_pending": false,
    "latest_receipt_verdict": "ok"
  },
  "review": { "level": "medio", "enabled": true }
}
```

## Alcance explícito

- `command` es una sugerencia legible, no un argv validado ni una llamada. Un
  cliente que quiera ejecutarlo debe pedir confirmación por su cuenta.
- La proporción y el valor de la delegación (`0030`) no cambian este paso: son
  evidencia para la persona, no una nueva transición.
- `WorkflowState` se serializa como nombre de variante dentro de un `NextStep`
  serializado; la CLI lo convierte a su etiqueta en español para que `state` y
  `next` digan lo mismo.
- No se persiste el paso. Se deriva cada vez y puede cambiar cuando cambian los
  archivos o el estado del PTY.

## Tests

- `crates/harpe-workflow/tests/next.rs`: 5 tests (una acción por estado, tabla
  total y única, etiquetas distintas, sólo las decisiones son humanas, prompt
  acotado sin texto no confiable y paso total para un panel sin evidencia).
- `crates/harpe-tui/tests/workflow_next.rs`: 2 tests (ayuda y derivación de
  sólo lectura sin escribir archivos).
- `crates/harpe-workflow/src/lib.rs`: la tabla y el render del prompt viven junto
  a la máquina de estados, sin dependencias nuevas del daemon.

## Verificación (Windows, 2026-11-27)

- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
  -D warnings`, `cargo test --workspace -j 1` y `cargo build --release`: en
  verde, con `CARGO_TARGET_DIR` aislado.
- `scripts/workflow-next-check.ps1`: 18 checks de extremo a extremo en verde.
  Igual que en `0030`, el script usa patrones ASCII porque Windows PowerShell
  5.1 puede leer un script UTF-8 sin BOM como ANSI.
- `git diff --check`: sin errores. No se hizo ninguna llamada a modelo ni se
  lanzó un panel.

## Consecuencias

- El flujo propio ya tiene un contrato mínimo común: estado, regla y un único
  paso válido, con el modelo reducido a ejecutar lo que la persona autoriza.
- El siguiente paso es la revisión humana de este slice; no hace falta una
  nueva pieza de protocolo.
