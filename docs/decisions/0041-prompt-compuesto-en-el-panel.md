# 0041 — Flujo propio, slice 27: prompt compuesto en el panel

Fecha: 2026-11-28
Estado: implementado; pendiente de revisión humana

## Contexto

`0039` dejó `harpe workflow prompt --text` listo para pegar en un panel, pero la
persona todavía tiene que copiar el bloque desde otra terminal. `0032` y `0040`
ya muestran el paso y las anotaciones en el título; este slice lleva el mismo
texto al panel enfocado sin ejecutarlo. El prompt sigue siendo una herramienta
manual: nadie decide por la persona ni escribe en su nombre.

## Decisión

1. **Atajo compuesto.** Con el prefijo armado, `P` (mayúscula) compone el
   prompt del panel enfocado. Se acepta aunque el terminal no reporte el
   modificador `Shift`, como ocurre en algunos PTYs; `p` (minúscula) sigue
   moviendo el foco y `P` sin prefijo sigue siendo una tecla ordinaria.
2. **Confirmación explícita.** Siempre aparece un modal `y/N` antes de escribir,
   también en paneles humanos. En un panel delegado con token, el mismo `y`
   habilita ese panel durante esa ejecución del mux; `n` o cualquier otra tecla
   descarta el texto. La confirmación no se persiste.
3. **Paste sin `Enter`.** El bloque de `0039` es multilínea; se aplana a una
   sola línea con las mismas palabras antes de pasar por `paste_to_bytes`. Así
   un pegado sin bracketed paste no convierte un salto de línea en un turno
   enviado. Se respeta el modo de pegado del child; no se agrega un `Enter`.
4. **Mismos datos, mismos filtros.** Se reutilizan `derive`, `next`, el perfil
   por panel, el valor de `harpe delegate value` y los observadores ya
   cacheados de traza y anotaciones. El candidato se congela de nuevo para el
   texto. `minimo` y `off` reducen el contenido igual que en la CLI; `--plain`
   no compone nada y lo reporta como aviso.
5. **Sin efectos.** No se ejecuta el paso, no se llama a un modelo, no se
   escriben archivos, no se crea ni cierra un panel y no hay daemon, protocolo,
   hooks ni configuración global nuevos.

## Interfaz

```text
Ctrl+B, P   # compone el prompt y abre "Pegar prompt en <id>? y/N · sin Enter"
y           # pega el texto en el panel enfocado, sin Enter
n / Esc     # descarta el texto; el panel queda como estaba
```

El aviso usa el mismo modal que ya existía para paneles ajenos; cuando se pide
un prompt, el título cambia a ` pegar prompt `. En un panel delegado todavía no
habilitado, `y` también equivale a la confirmación `y/N` de `0029`.

## Alcance explícito

- No es un envío automático: el prompt queda en el buffer del PTY y la persona
  decide si lo edita o lo envía.
- No cambia los atajos `Prefijo+f`, `Prefijo+t/T`, `Prefijo+w/W`,
  `Prefijo+c/a/x` ni el resize.
- No sustituye a `harpe workflow handoff` ni a `harpe delegate trace`; empaqueta
  las mismas observaciones acotadas en el formato de `0039`.
- No expone notas, lentes, rutas, tokens ni hashes completos en el modal ni en
  el texto pegado.

## Tests

- `crates/harpe-tui/tests/mux_prompt_paste.rs`: 4 tests de contrato (mayúscula
  vs. minúscula, tecla sin prefijo, confirmación `y/N`, bloque plano y pegado
  con/sin bracketed paste).
- `crates/harpe-tui/src/mux_run.rs`: `flatten_for_paste` y `confirm_answer` son
  funciones puras, usadas por el bucle interactivo.
- Regresión: `workflow_prompt.rs`, `mux.rs`, `tabs.rs`, `tab_management.rs`,
  `annotations_severity.rs` y `plain_mode.rs`.

## Verificación (Windows, 2026-11-28)

- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
  -D warnings`, `cargo test --workspace -j 1` y `cargo build --release`: en
  verde, con `CARGO_TARGET_DIR` aislado.
- `scripts/mux-prompt-paste-check.ps1`: 16 checks de extremo a extremo en verde;
  comprueba los contratos de pegado y que el texto compartido conserva el
  esquema, los límites y el filtro de secretos.
- Regresión en verde: `workflow-prompt-check.ps1` y
  `annotations-severity-check.ps1`, además de `workflow_prompt.rs`, `mux.rs`,
  `tabs.rs`, `tab_management.rs`, `annotations_severity.rs` y `plain_mode.rs`.
- `git diff --check`: sin errores. No se lanzó un panel ni se llamó a un modelo.

## Consecuencias

- El flujo queda a un atajo de distancia del panel enfocado sin dejar de ser
  manual.
- El siguiente paso es la revisión humana de este slice; no hace falta una
  nueva pieza de protocolo.
