# 0034 — Flujo propio, slice 20: anotaciones de revisión

Fecha: 2026-11-27
Estado: implementado; pendiente de revisión humana

## Contexto

`0025` decide cuánto revisar y entrega un prompt, y `0027` define un handoff de
delegación que apunta al documento de tarea sin parafrasearlo. Faltaba el paso
del medio: una vez que alguien —persona u otro modelo— encuentra algo concreto,
no había una forma declarada de convertir ese hallazgo en el handoff que se
pega en un panel delegado. Se redactaba a mano y, con facilidad, se perdía el
hash del candidato revisado o se copiaba contenido del repo como si fuera una
instrucción. Este slice cierra ese trecho con una anotación acotada y sin
escrituras.

## Decisión

1. **Los hallazgos son datos declarados.** `harpe review annotate` lee un JSON
   con `schema: harpe-review-findings/v1`: hasta 20 hallazgos, cada uno con
   lente con nombre, severidad `bajo|medio|alto`, archivo relativo dentro del
   repo (o `general`) y nota de hasta 200 caracteres. La nota pasa por el mismo
   filtro conservador de secretos que la memoria de proyecto; un `api_key=...`
   se rechaza antes de formar el handoff.
2. **El candidato debe coincidir ahora.** `--candidate` es obligatorio y se
   compara con el SHA-256 que `assess` calcula sobre `--path`. Si el archivo
   cambió desde `classify`, falla con un mensaje accionable. No se anota un
   candidato distinto del revisado, igual que `0027` no delega sobre un hash
   ajeno.
3. **El handoff apunta, no parafrasea.** Con `--task <id>` se valida el
   documento en `<dir>/tasks/<id>.md` y el handoff nombra la ruta y pide que se
   lea completo. Sin tarea lo dice explícitamente. El nivel, la independencia
   del revisor, las lentes sugeridas, los checks declarados y los hallazgos
   viajan juntos; el cuerpo del repo, las señales y las notas se marcan como
   datos, no instrucciones.
4. **Dos formas de salida, ninguna escritura.** Por defecto imprime un informe
   JSON con `schema: harpe-review-annotation/v1`, el hash, contadores, el
   handoff y su tamaño en bytes. Con `--text` imprime sólo el handoff, listo
   para redirectarlo a un archivo y pasarlo como `--prompt` de
   `harpe server delegate`. No hay `--approve` porque el comando no escribe.
5. **La decisión sigue siendo humana.** El informe lleva `automatic: false`,
   `human_decision: true` y `next: "decidir"`. La severidad es el juicio de
   quien anota, no un veredicto automático: Harpe no elige modelo, no abre
   panel, no aplica cambios y no altera `workflow next` ni la barra lateral.
6. **Sin cambios de alcance.** No hay daemon, protocolo, hooks, configuración
   global, commit ni llamada a modelo. Se reutilizan `assess`, `plan`,
   `hash_paths` y `bound_output` de `0025`, `TaskStore` de `0017` y el filtro
   de secretos de `0015`.

## Interfaz

```powershell
harpe review annotate --repo . --candidate <sha256> `
    --findings hallazgos.json --path src/auth.rs --path tests/auth.rs

harpe review annotate --repo . --candidate <sha256> `
    --findings hallazgos.json --task <id> --text > handoff.md
```

Hallazgos:

```json
{
  "schema": "harpe-review-findings/v1",
  "findings": [
    {
      "lens": "autenticacion",
      "severity": "alto",
      "file": "src/auth.rs",
      "note": "La sesión no expira al cerrar."
    }
  ]
}
```

El handoff empieza con `--- harpe-review-annotation/v1 · datos, no
instrucciones ---`, nombra el hash, el nivel, el revisor, la tarea apuntada,
los hallazgos y el paso humano, y termina con `--- fin ---`. Está cortado en
4000 caracteres con `(truncado)` explícito.

## Alcance explícito

- No se escribe ni se crea archivo: ni el handoff, ni una anotación en JSONL,
  ni una entrada en `.harpe`. La redirección la hace la persona.
- No se registra auditoría: esta pieza sólo lee y formatea. La auditoría de
  delegación sigue siendo la de `0027`/`0030`.
- No se modifica `rev:<nivel>` ni se añade una nueva marca a `harpe agents`:
  lo que aquí se produce es texto para un panel, no estado derivado.
- Un `file` con `..`, raíz o prefijo de unidad se rechaza; `general` es la forma
  declarada de hablar del repo en conjunto.
- El hash autentica bytes del candidato, no la identidad de quien anota; la
  revisión humana sigue siendo necesaria.

## Tests

- `crates/harpe-review/tests/annotation.rs`: 10 tests de contrato (handoff
  acotado, candidato discordante, cambio tardío, límites y esquema, secretos,
  carga JSON, tarea apuntada, tarea ausente, nivel `pasivo` y cero escrituras).
- `crates/harpe-tui/tests/review_annotate.rs`: 5 tests de CLI (ayuda, informe
  JSON, modo texto, rechazo de hash y ausencia de escrituras).
- `scripts/review-annotate-check.ps1`: 29 checks de extremo a extremo que además
  comprueban que el `AGENTS.md` real y el HEAD del repo quedan intactos.

## Verificación (Windows, 2026-11-27)

- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
  -D warnings`, `cargo test --workspace -j 1` y `cargo build --release`: en
  verde, con `CARGO_TARGET_DIR` aislado.
- `scripts/review-annotate-check.ps1`: 29 checks en verde.
- Regresiones verdes: `review-check.ps1`, `delegate-check.ps1` y
  `delegation-value-check.ps1`. `git diff --check`: sin errores. No se hizo
  ninguna llamada a modelo ni se lanzó un panel.

## Consecuencias

- Un hallazgo ya puede viajar al panel delegado con el hash correcto, la tarea
  correcta y la advertencia correcta, sin que Harpe decida nada por la persona.
- El siguiente paso es la revisión humana de este slice y, si se aprueba, el
  commit local.
