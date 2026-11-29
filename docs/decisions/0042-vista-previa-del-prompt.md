# 0042 — Flujo propio, slice 28: vista previa del prompt en el modal

Fecha: 2026-11-28
Estado: implementado; pendiente de revisión humana

## Contexto

`0041` abre un modal `y/N` antes de pegar el prompt compuesto, pero el modal
sólo nombra el panel. La persona decide sobre un texto que no puede ver. Este
slice muestra un extracto acotado del mismo bloque, con su tamaño y el perfil
del panel, sin convertir la confirmación en un envío ni en una escritura.

## Decisión

1. **Extracto del texto pegado.** La vista previa sale del texto aplanado que
   realmente llega al PTY, no del bloque multilínea. Así no sugiere saltos de
   línea que el pegado no va a producir. Se corta por carácter (no por byte) en
   52 caracteres y termina en `…` cuando hay más; nunca incluye `CR` ni `LF`.
2. **Tamaño y perfil.** Debajo del extracto se muestran las líneas y los bytes
   del bloque compuesto, los bytes del texto pegado y la etiqueta del perfil del
   panel congelada al componer (`equilibrado`, `minimo`, `riguroso`, `off` o
   `error`). Si el extracto se cortó, se añade `· acotado`.
3. **Sin efectos nuevos.** La vista previa no escribe archivos, no crea ni
   cierra paneles, no envía teclas, no llama a un modelo y no toca el daemon,
   el protocolo, los hooks ni la configuración global. Sigue rigiendo el mismo
   `y/N`: `n` o cualquier otra tecla descarta, `y` pega sin `Enter`.
4. **Datos acotados.** El extracto se lee desde el principio del bloque de
   `0039`, que ya filtra notas, lentes, rutas, tokens y hashes completos. Lo que
   quede más allá del límite nunca entra en el modal. El panel ajeno sin prompt
   conserva su modal original, sin extracto.

## Interfaz

```text
Ctrl+B, P                       # compone y abre el modal
┌ pegar prompt ──────────────────────────────────────────┐
│Pegar prompt en <id>? y/N · sin Enter                  │
│Vista: --- harpe-workflow-prompt/v1 · datos, no ins…    │
│8 líneas · 1234 bytes · 1180 pegados · equilibrado     │
└────────────────────────────────────────────────────────┘
y                               # pega el texto, sin Enter
n / Esc                         # descarta sin tocar el panel
```

## Alcance explícito

- No cambia el atajo, el orden de las teclas ni la semántica de `Prefijo+p`.
- No expone el bloque completo en el modal: sólo el extracto y los contadores.
- No persiste la vista previa ni el perfil; ambos viven en memoria durante la
  ejecución del mux y desaparecen al confirmar o descartar.
- `--plain` sigue sin componer ni mostrar la vista previa.

## Tests

- `crates/harpe-tui/tests/mux_prompt_preview.rs`: 5 contratos puros (extracto
  acotado de una sola línea, conteo de líneas/bytes, texto corto sin elipsis,
  secreto más allá del límite y corte en frontera de carácter no ASCII).
- `crates/harpe-tui/src/mux_run.rs`: `prompt_preview` y `PREVIEW_MAX_CHARS` son
  públicos y puros; el bucle interactivo sólo arma el modal.
- Regresión: `mux_prompt_paste.rs`, `workflow_prompt.rs`, `mux.rs`, `tabs.rs`,
  `tab_management.rs`, `annotations_severity.rs` y `plain_mode.rs`.

## Verificación (Windows, 2026-11-28)

- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
  -D warnings`, `cargo test --workspace -j 1` y `cargo build --release`: en
  verde, con `CARGO_TARGET_DIR` aislado.
- `scripts/mux-prompt-preview-check.ps1`: 13 checks de extremo a extremo en
  verde; comprueba los contratos de la vista previa y que el bloque que alimenta
  el modal sigue acotado, marcado como dato y sin escribir archivos.
- Regresión en verde: `mux-prompt-paste-check.ps1`, `workflow-prompt-check.ps1`
  y `annotations-severity-check.ps1`, además de los tests de integración del
  mux y del perfil.
- Verificación interactiva con OpenCode real: `Ctrl+B,P` abre el modal con el
  extracto, `8 líneas · 582 bytes · 582 pegados · equilibrado · acotado`; `n`
  descarta sin pegar y `y` deja el bloque en una sola línea dentro del input,
  sin enviar un turno.
- `git diff --check`: sin errores. No se lanzó un modelo ni se escribió fuera de
  `target/`.

## Consecuencias

- La persona ve qué va a pegar antes de autorizarlo, sin que el mux decida por
  ella.
- El siguiente paso es la revisión humana de este slice; no hace falta una
  nueva pieza de protocolo.
