# 0161 — Workflow configurable sin estados nuevos

Fecha: 2026-12-05. Repo `ab854ec`, 151 targets. Sin red. Sin dependencias nuevas.

## Contexto

El motor de workflow es determinista: recorre `TRANSITIONS` en orden y devuelve
la primera regla que coincide. La 0.5a abrió la escritura de configuración desde
la web para cinco archivos. La 0.5b suma `workflow.json` para ajustar gates,
etiquetas y comandos **sin** agregar estados, transiciones ni expresiones.

## Esquema

`workflow.json` (`harpe-workflow-config/v1`, máx. 8 KB, `deny_unknown_fields`):

```json
{
  "schema": "harpe-workflow-config/v1",
  "gates": {
    "permission": true,
    "decision_pending": true,
    "failed_receipt": true,
    "evidence_stale": true,
    "evidence_missing": true,
    "ack_required": true
  },
  "labels": {
    "decide": "decidir",
    "verify": "verificar",
    "deliver": "entregar",
    "continue": "continuar"
  },
  "commands": {
    "decide": "harpe review ack --approve"
  }
}
```

- Gate ausente = `true`; label ausente = la palabra actual. `labels` admite
  hasta 24 caracteres y `commands` hasta 200, sin caracteres de control.
- `commands` es opcional y sus cuatro claves también: una clave ausente usa el
  comando actual. Harpe **no ejecuta** ningún comando; sólo lo muestra/copia.
- `ack_required` mapea a la regla `ack-required`. Al apagarlo, un recibo `ok`
  ligado al candidato llega a `listo` sin acuse, pero la UI muestra
  `acuse: no exigido` (nunca un default escondido).

## Integración

- `harpe-workflow::Config`, `Config::load(dir) -> (Config, Option<String>)`,
  `derive_with(inputs, &Config)` y `next_with(inputs, &Config)`.
- `derive()`/`next()` quedan como envoltorios con `Config::default()`, así que
  sin archivo el comportamiento es idéntico al anterior.
- Un gate apagado saltea su regla y sigue con la siguiente en orden;
  `ready`, `verifying` y `working` no se apagan.
- Sólo cambian `label` y `command` de `NextStep`/`NextAction`; el `kind` y el
  `rule` no cambian. El paso de acuse conserva su palabra `acusar` y su comando.
- Lectores: `harpe workflow state/next/handoff/prompt`, el `e` del mux y
  `/api/state` cargan el archivo una vez por observación y pasan `&Config`.
  Un archivo inválido no rompe nada: se usa el default y el error acotado se ve
  en `e` y en el banderín de `/workspace`.
- `/config` suma `workflow` a la allowlist (sexto archivo) con el mismo editor
  JSON, `WorkflowConfig::parse_text` y la nota visible `RDD: acuse no exigido`.
- `/api/state` agrega `flow.ack_required` y `workflow_error` (aditivo).

## Límites

- No hay estados ni transiciones nuevas, ni expresiones, scripts o shell.
- No cambia el orden de las reglas ni el guion del prompt de handoff fuera de
  labels/comandos.
- No toca `profile.json` ni `review.json`.
- La validación del navegador es sólo sintaxis; el servidor es la autoridad.
- El acuse se puede apagar desde `/config`, con aviso visible en la página y en
  `e`.

La 0.5b deja **41 piezas** y **152 targets**.
