# 0030 — Flujo propio, slice 16: valor de la delegación

Fecha: 2026-11-27
Estado: implementado; pendiente de revisión humana

## Contexto

La sección 5.6 del documento base pide dos cosas que todavía no estaban
cubiertas: mostrar el costo antes de lanzar un panel extra y **registrar si la
delegación valió la pena**. El primer punto ya lo resolvían `harpe delegate
plan` y `0027`: archivos, bytes, profundidad y paneles. El segundo faltaba: el
audit de `0027` y `0028` guarda lo que se lanzó, nunca lo que sirvió. Sin ese
cierre, el benchmark de `0023` podía medir pasos y bytes, pero no si el panel
ajeno aportó algo.

`0029` cerró la interfaz del mux para paneles ajenos. Esta pieza cierra el
circuito sin tocar el daemon, el protocolo ni la interfaz del mux: la persona
que lanzó o manejó el panel escribe un veredicto acotado y el motor publica un
resumen derivado de archivos.

## Decisión

1. **El veredicto es humano y declarado.** Tres valores: `valio`, `no_valio` e
   `incierto`, con el deletreo acentuado español aceptado en la CLI. Ningún
   modelo lo infiere y ningún check automático lo escribe.
2. **Se atribuye a una delegación real.** La clave es el par `(worktree,
   candidato SHA-256)`. `harpe delegate outcome` busca una línea `apply` (CLI)
   o `launch` (daemon) previa para ese worktree; con `--candidate` se
   desambigua si el mismo worktree tiene más de un candidato. Un worktree
   desconocido, un hash ausente o un candidato sin 64 caracteres se rechazan.
3. **El audit sigue siendo append-only.** El veredicto se añade a
   `.harpe/delegations.jsonl` con `schema` propio
   (`harpe-delegate-value/v1`), fecha, motivo copiado de la delegación, nota y
   veredicto. Ya existe un resultado para ese par: se rechaza; nunca se
   sobrescribe. El token de `0028` sigue sin aparecer.
4. **La nota está acotada y filtrada.** Máximo 200 caracteres, no vacía y
   revisada con el mismo heurístico conservador de secretos que
   `harpe memory`. Un error de validación nunca reproduce la nota.
5. **El informe es de sólo lectura.** `harpe delegate value` agrupa `apply` y
   `launch` por delegación, cuenta paneles, pendientes y medidos, y publica la
   proporción `valio / (valio + no_valio)`. `incierto` se cuenta aparte y no
   entra en la proporción. Las líneas ilegibles se ignoran con aviso acotado.
6. **El costo sigue siendo honesto.** La línea `apply` ahora incluye `files` y
   `bytes` congelados en el plan. El informe suma ese costo por motivo y
   separa el total del costo de las delegaciones ya medidas. No estima tokens
   ni tiempo. El histórico sigue siendo legible: los campos nuevos son
   aditivos y las líneas viejas cuentan como cero.
7. **Sin cambios de alcance.** No hay daemon nuevo, protocolo, hooks,
   configuración global ni llamada a modelo. La persona decide cuándo registrar
   y qué hacer con el informe.

## Interfaz

```powershell
harpe delegate outcome --worktree <ruta> --verdict valio `
  --note 'encontro la causa del fallo'
harpe delegate outcome --worktree <ruta> --candidate <sha> `
  --verdict no_valio --note 'leyo sin aportar'
harpe delegate value
```

Ejemplo de salida acotada del informe:

```json
{
  "schema": "harpe-delegate-value/v1",
  "delegations": 2,
  "panels": 1,
  "measured": 1,
  "pending": 1,
  "valio": 1,
  "no_valio": 0,
  "incierto": 0,
  "ratio": 1.0,
  "files": 2,
  "bytes": 42,
  "measured_files": 1,
  "measured_bytes": 21,
  "by_reason": [
    { "reason": "explorar", "delegations": 2, "valio": 1, "no_valio": 0 }
  ],
  "warnings": []
}
```

## Alcance explícito

- Un mismo worktree con dos candidatos distintos produce dos grupos distintos;
  sin `--candidate` se elige la última delegación encontrada. Es una decisión
  deliberada: el audit es append-only y no se reescribe.
- `value` no elimina ni repara líneas: sólo advierte cuántas no pudo leer.
- La proporción no es una métrica de calidad del modelo: mide la decisión
  humana sobre un panel concreto y debe leerse junto al motivo y al costo.
- Los valores de `verdict` se serializan en `snake_case` (`no_valio`), mientras
  las etiquetas para personas son `valió`, `no valió` e `incierto`.

## Tests

- `crates/harpe-delegate/tests/value.rs`: 6 tests (validación de veredictos,
  delegación desconocida, nota vacía/larga/con secreto, unicidad del resultado,
  resumen pendiente/medido, líneas `launch` del daemon y líneas ilegibles, y
  motivo derivado de una tarea difusa).
- `crates/harpe-tui/tests/delegate_value.rs`: 2 tests de CLI (ayuda y rechazo
  del veredicto sin eco de la nota ni escritura).
- `crates/harpe-delegate/src/lib.rs`: el `apply` existente pasa a auditar
  `files` y `bytes`.

## Verificación (Windows, 2026-11-27)

- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
  -D warnings`, `cargo test --workspace -j 1` y `cargo build --release`: en
  verde, con `CARGO_TARGET_DIR` aislado.
- `scripts/delegation-value-check.ps1`: 26 checks de extremo a extremo en verde.
  Usa valores ASCII en la CLI porque Windows PowerShell 5.1 puede leer un
  script UTF-8 sin BOM como ANSI; el parseo con acentos está cubierto por los
  tests Rust.
- `git diff --check`: sin errores. No se hizo ninguna llamada a modelo ni se
  lanzó un panel delegado.

## Consecuencias

- El flujo propio ya registra no sólo qué se delegó, sino si valió la pena, y
  lo hace en el mismo archivo legible que el daemon ya audita.
- El siguiente paso es la revisión humana de este slice; no hace falta una
  nueva pieza de protocolo.
