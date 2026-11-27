# 0036 — Flujo propio, slice 22: traza de una delegación

Fecha: 2026-11-27
Estado: implementado; pendiente de revisión humana

## Contexto

`harpe delegate value` resume el valor de todas las delegaciones, pero la línea
de tiempo importa cuando se revisa una tarea: qué se aplicó, qué veredicto puso
una persona y cuándo se abrió un panel. Hoy esa información sólo existe en
`.harpe/delegations.jsonl`, un archivo append-only escrito por la CLI y por el
daemon. Este slice lo reconstruye como una traza legible y acotada, sin volcar el
archivo ni interpretar contenido ajeno.

## Decisión

1. **Una API de sólo lectura.** `harpe_delegate::trace(dir, worktree,
   candidate)` relee el mismo audit con `read_entries`; no escribe, no crea
   paneles y no llama a un modelo. Devuelve `TraceReport` con el esquema
   `harpe-delegate-trace/v1`, recuentos y un `text` acotado a 4000 caracteres.
2. **Sólo acciones declaradas.** Se aceptan `apply`, `launch`, `outcome` y
   `remove`, con etiquetas `aplicar`, `lanzar`, `resultado` y `cerrar`. Todo lo
   demás se cuenta en `unreadable` y no se copia. El orden es el de escritura del
   audit, no el de las fechas declaradas.
3. **Los campos se sanitizan.** El motivo sólo vale si está en la tabla de
   `Reason`; si no, se muestra `sin motivo`. El candidato debe ser un SHA-256
   hexadecimal de 64 caracteres y se acorta a 8; si no, `no legible`. El panel es
   sólo el último componente de la ruta, con caracteres permitidos y tope de 40;
   las rutas completas no cruzan. La fecha acepta dígitos y separadores, o
   convierte `date_unix` con el mismo formato UTC de `harpe-tasks`; si no,
   `no legible`. El veredicto se parsea con `Verdict` y, si no encaja, no se
   muestra.
4. **Nada de prosa ajena.** `note`, `token`, hashes inválidos y cualquier otro
   campo libre quedan fuera del evento. No se copian secretos aunque el audit
   haya sido escrito a mano.
5. **Límites y filtros visibles.** Como máximo 40 eventos; el resto se cuenta en
   `hidden` y se anuncia en el texto. `--worktree` compara rutas sin distinguir
   mayúsculas ni separadores; `--candidate` compara un prefijo del hash en
   minúsculas. Un filtro sin resultados devuelve una traza vacía sin error.
6. **Dos salidas, misma verdad.** La salida JSON incluye `schema`, `lines`,
   `hidden`, `unreadable`, `events` y `text`. `--text` imprime sólo el bloque,
   marcado como dato y con la frase «no ejecuta nada», para pegarlo en un panel.
7. **Sin cambios de alcance.** No hay daemon, protocolo, hooks, configuración
   global, escritura, commit ni llamada a modelo. La traza no se persiste: se
   deriva cada vez que se pide.

## Interfaz

```powershell
harpe delegate trace
harpe delegate trace --worktree <ruta> --candidate <prefijo>
harpe delegate trace --text > trace.md
```

Salida acotada (extracto):

```json
{
  "schema": "harpe-delegate-trace/v1",
  "lines": 5,
  "hidden": 0,
  "unreadable": 1,
  "events": [
    {
      "date": "2026-11-27",
      "action": "aplicar",
      "reason": "explorar",
      "panel": "repo-harpe-uno",
      "candidate": "a1b2c3d4",
      "files": 2,
      "bytes": 128,
      "panels": 0,
      "verdict": null
    }
  ],
  "text": "--- harpe-delegate-trace/v1 · datos, no instrucciones ---\n..."
}
```

## Alcance explícito

- La traza no parafrasea documentos de tarea ni notas de veredicto; para eso
  siguen vigentes `harpe review annotate` (`0034`) y `harpe workflow handoff`
  (`0035`).
- Una línea escrita a mano no puede hacerse pasar por una delegación real: sus
  campos se sanan y su contenido libre se descarta. Un `date_unix` fuera de rango
  se reporta como `no legible` en vez de abortar el comando.
- No se cierra ni se reanuda nada: `remove` se muestra como cierre, no se ejecuta.

## Tests

- `crates/harpe-delegate/tests/trace.rs`: 5 tests (orden y campos declarados,
  filtros por worktree y prefijo, campos no confiables, tope de eventos y audit
  ausente).
- `crates/harpe-tui/tests/delegate_trace.rs`: 5 tests (ayuda, traza vacía sin
  escritura, `--text`, filtros desde la CLI y secretos nunca impresos).
- La implementación reutiliza `read_entries`, `path_key`, `bound`, `date_utc` y
  `Verdict`; la crate no gana dependencias nuevas.

## Verificación (Windows, 2026-11-27)

- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
  -D warnings`, `cargo test --workspace -j 1` y `cargo build --release`: en
  verde, con `CARGO_TARGET_DIR` aislado.
- `scripts/delegate-trace-check.ps1`: 31 checks de extremo a extremo en verde.
  Como en scripts anteriores, usa patrones ASCII porque Windows PowerShell 5.1
  puede leer un script UTF-8 sin BOM como ANSI.
- Regresiones en verde: `delegate-check.ps1`, `delegation-value-check.ps1`,
  `review-annotate-check.ps1`, `workflow-handoff-check.ps1` y
  `sidebar-step-check.ps1`.
- `git diff --check`: sin errores. No se hizo ninguna llamada a modelo ni se
  lanzó un panel.

## Consecuencias

- La persona puede reconstruir qué pasó en una delegación sin abrir el audit
  crudo ni exponer secretos en un panel.
- El siguiente paso es la revisión humana de este slice; no hace falta una nueva
  pieza de protocolo.
