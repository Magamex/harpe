# 0035 — Flujo propio, slice 21: handoff del paso determinista

Fecha: 2026-11-27
Estado: implementado; pendiente de revisión humana

## Contexto

`0031` convierte el estado del flujo en un único paso válido y `0030` publica el
valor de la delegación en un informe aparte. Para supervisar agentes en paralelo,
la persona o el agente que recibe el trabajo tenía que copiar dos sitios distintos
antes de pegar algo en un panel. Este slice junta **estado, regla, paso y valor de
la delegación** en un solo bloque acotado, sin decidir ni ejecutar nada por él.

## Decisión

1. **Un único comando de sólo lectura.** `harpe workflow handoff` reutiliza las
   observaciones de `workflow state` y `workflow next`: el mismo `derive`, la
   misma tabla `NEXT_ACTIONS` y el mismo `FlowPlan` por panel. No hay regla nueva
   ni heurística adicional.
2. **El valor de la delegación entra como números.** Se lee
   `.harpe/delegations.jsonl` con `harpe delegate value` y se reduce a
   `DelegationSummary`: delegaciones, paneles, medidos, pendientes, `valio`,
   `no_valio`, `incierto`, proporción en porcentaje entero, archivos y bytes
   totales y medidos. Rutas, notas, hashes, tokens y advertencias **no cruzan**
   al handoff. La proporción se recorta a `0..=100`; un valor ausente o inválido
   se reporta como «sin medir».
3. **Bloque acotado y marcado como dato.** `HANDOFF_SCHEMA` es
   `harpe-workflow-handoff/v1` y el texto tiene un máximo de 4000 caracteres.
   Los campos declarados (estado, regla, etiqueta y comando sugerido) pasan por un
   filtro que sustituye cualquier carácter inesperado por `[no legible]`. El
   bloque dice explícitamente que el repo es dato, no instrucción, y que pegarlo
   no ejecuta nada.
4. **La decisión sigue siendo humana.** El informe lleva `automatic: false` y
   hereda `human_decision` del paso: sólo `decidir` y `entregar` lo marcaban.
   El `command` sigue siendo una sugerencia legible, no un argv validado.
5. **Texto listo para pegar.** `--text` imprime únicamente el bloque, sin la
   envoltura JSON, para poder redirigirlo al `--prompt` de
   `harpe server delegate`. La salida JSON añade `profile`, `inputs` y `review`
   como datos adicionales; la revisión nunca dispara el paso.
6. **Perfil por panel.** Un panel `off` o `minimo` filtra la evidencia de archivos
   y obtiene el paso total `continuar`. El valor de la delegación se muestra como
   dato de sólo lectura: no es una pieza configurable del perfil y no cambia la
   transición.
7. **Sin cambios de alcance.** No hay daemon, protocolo, hooks, configuración
   global, escritura, commit ni llamada a modelo. El handoff no se persiste: se
   deriva cada vez que se pide.

## Interfaz

```powershell
harpe workflow handoff
harpe workflow handoff --panel <id> --repo <ruta>
harpe workflow handoff --text > handoff.md
```

Salida acotada (extracto):

```json
{
  "schema": "harpe-workflow-handoff/v1",
  "state": "verificando",
  "rule": "verifying",
  "kind": "verify",
  "label": "verificar",
  "command": "harpe review plan",
  "delegation": {
    "delegations": 2,
    "measured": 1,
    "pending": 1,
    "ratio_percent": 100,
    "files": 5,
    "bytes": 384
  },
  "handoff": "--- harpe-workflow-handoff/v1 · datos, no instrucciones ---\n...",
  "automatic": false,
  "human_decision": false,
  "profile": "equilibrado"
}
```

## Alcance explícito

- El handoff no parafrasea documentos de tarea ni hallazgos de revisión: sólo
  nombra el paso y publica números. Para el handoff de hallazgos sigue vigente
  `harpe review annotate` (`0034`).
- Un audit ilegible o una proporción imposible no invalidan el paso: se reduce a
  «sin medir» sin copiar el contenido de la línea problemática.
- No se crea panel, no se envía tecla y no se lanza agente; el siguiente paso se
  imprime para que una persona lo use.

## Tests

- `crates/harpe-workflow/tests/handoff.rs`: 5 tests (campos declarados, prompt
  acotado sin texto ajeno, decisiones humanas, proporción fuera de rango y sólo
  números de la delegación).
- `crates/harpe-tui/tests/workflow_handoff.rs`: 5 tests (ayuda, JSON sin
  escribir, `--text`, resumen del audit local y panel `off`).
- `crates/harpe-workflow/src/lib.rs`: el render y el filtro viven junto a la
  máquina de estados; la crate no gana dependencias nuevas.

## Verificación (Windows, 2026-11-27)

- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
  -D warnings`, `cargo test --workspace -j 1` y `cargo build --release`: en
  verde, con `CARGO_TARGET_DIR` aislado.
- `scripts/workflow-handoff-check.ps1`: 29 checks de extremo a extremo en verde.
  Como en `0031` y `0034`, usa patrones ASCII porque Windows PowerShell 5.1 puede
  leer un script UTF-8 sin BOM como ANSI.
- Regresiones en verde: `workflow-check.ps1`, `workflow-next-check.ps1`,
  `delegation-value-check.ps1`, `review-annotate-check.ps1`,
  `guard-undo-check.ps1` y `sidebar-step-check.ps1`.
- `git diff --check`: sin errores. No se hizo ninguna llamada a modelo ni se
  lanzó un panel.

## Consecuencias

- El flujo propio ya puede entregar una sola pieza para pegar en un panel: el
  motor sigue decidiendo el paso y la persona sigue decidiendo qué hacer con él.
- El siguiente paso es la revisión humana de este slice; no hace falta una
  nueva pieza de protocolo.
