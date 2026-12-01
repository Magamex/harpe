# 0082 — Memoria del proyecto en sesiones del mux

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `f5bacd8`

## Contexto

`harpe server new --memory-dir` inyecta el resumen acotado de memoria en el
comando de arranque, pero las sesiones creadas desde el picker (`0068`) no lo
hacían: el formulario sólo hablaba con `session.create` y el digest nunca
llegaba al agente. El flujo propio quedaba a medias justo en el camino que el
mux ya ofrece para lanzar agentes.

## Decisión

1. **`harpe mux --memory-dir <ruta>` es opt-in.** Igual que en `server new`, no
   hay inyección si la bandera falta, el store está vacío o el presupuesto es
   cero. El directorio se pasa tal cual; no se toca `.harpe` ni la configuración
   global.
2. **Mismos límites que el perfil.** Al arrancar, el mux calcula
   `memory_budget(None, None)` del perfil efectivo; sin perfil usa 10 entradas y
   2000 caracteres, los mismos defaults de `server new`. El digest se reconstruye
   en cada creación, no se cachea entre sesiones.
3. **Una sola implementación.** La función `command_with_memory` se movió de
   `main.rs` a `harpe_tui::memory::with_memory`; `server new` y el picker la
   comparten. Sigue usando `harpe_memory::inject`: OpenCode recibe o extiende
   `--prompt`; cualquier otro comando reemplaza `@harpe-memory@`; `opencode run`
   se rechaza.
4. **Errores sin perder el formulario.** Si el store falla o el comando no
   admite la inyección, se muestra `memoria: …` y el formulario sigue abierto;
   no se llama a `session.create`. El cwd editable de `0078` se aplica después
   de la inyección, sobre el comando ya modificado.

## Alcance explícito

- No se escribe `AGENTS.md`, no se instalan hooks y no se lee configuración
  global; el digest viaja como argumento, etiquetado como datos.
- El comando resultante, con el digest, es el que el daemon lista en
  `session.list`; el picker lo muestra recortado y `c` lo copia igual que una
  sesión creada por `server new`. El filtro conserva sus topes.
- No hay inyección automática sin `--memory-dir`, ni memoria por panel, ni
  edición del digest en el formulario.
- No cambia el protocolo: `session.create` ya aceptaba el comando final.

## Tests

- `memory_inject.rs` nace con 4 contratos: sin directorio/store vacío no toca el
  comando; el placeholder recibe el contexto acotado; OpenCode recibe/extiende
  `--prompt` y `opencode run` se rechaza; límite o presupuesto cero desactivan
  la inyección.
- `server.rs` conserva la comprobación de `--cwd` y el resto de la CLI; el
  helper compartido no cambia sus firmas públicas.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all.ps1` en verde (`OK targets: 104`,
  `Failed targets: 0`).

## Verificación (Windows, 2026-11-30)

- PTY real con un store con `Usar sysinfo`, daemon privado y
  `harpe mux --memory-dir`. Se abrió el picker, `n`, `opencode`, `Enter`; el
  `session.list` del daemon mostró el comando nuevo con `--prompt`, el rótulo
  `Contexto de memoria de Harpe` y la entrada `Usar sysinfo`, confirmando que
  el digest llegó antes de `session.create`.
- `Prefijo+d` desadjuntó. El daemon privado, la terminal y el directorio
  aislado bajo `target/` quedaron cerrados y borrados.

## Consecuencias

- `with_memory` es la única puerta de inyección para CLI y mux; cualquier
  agente nuevo debe respetar sus reglas de OpenCode/placeholder.
- `run_mux` necesita `--memory-dir` y los límites del perfil; si mañana se
  quiere inyección automática, debe ser una decisión explícita y probada, no un
  default silencioso.
- `0082` no reescribe `0016`: el resumen sigue siendo datos y el daemon sigue
  recibiendo un comando ya construido.
