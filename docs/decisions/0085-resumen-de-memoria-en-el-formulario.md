# 0085 — Resumen de memoria en el formulario de sesión nueva

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `b599012`

## Contexto

`0082` hizo que `harpe mux --memory-dir` inyectara el digest acotado en las
sesiones creadas desde el picker, pero el formulario no lo decía: el operador
escribía el comando sin saber si el agente recibiría memoria, si el store estaba
vacío o cuánto presupuesto se usaría. El dato ya estaba en el perfil y en el
store; faltaba enseñarlo sin volcar el contenido.

## Decisión

1. **Un resumen de sólo lectura.** `MemoryPreview` tiene cuatro estados:
   `Disabled` (sin directorio o presupuesto cero), `Empty` (store sin entradas),
   `Ready { entries, chars, max_chars }` (se inyectará) y `Error` (no se pudo
   leer). La etiqueta dice entradas, caracteres y si habrá inyección; nunca
   incluye títulos, cuerpos, rutas ni el detalle del error.
2. **Una sola lectura compartida.** `memory_prompt` concentra el digest que usa
   `with_memory`; `preview` cuenta entradas y caracteres con la misma función.
   Si inyección y resumen divergieran, el formulario mentiría.
3. **Se calcula al abrir, no en cada tecla.** Al detectar que el formulario
   acaba de abrirse, el mux rellena `NewSessionForm.memory` una vez con
   `preview(dir, limit, max_chars)`. Mientras se escribe el comando o el cwd no
   se vuelve a leer el store.
4. **El formulario conserva su geometría.** La línea gris
   `memoria: ...` ocupa la fila que antes era la pista; la pista de `Tab` baja
   una fila cuando hay resumen. El cursor, `Tab`/`BackTab`, `Enter` y `Esc` no
   cambian, y los límites de comando/cwd siguen intactos.

## Alcance explícito

- No se muestra el digest, ni un extracto, ni títulos o rutas; sólo el tamaño y
  la decisión de inyectar.
- No se edita memoria desde el formulario, no se recarga tras un error y no hay
  tecla nueva.
- El presupuesto sale del perfil efectivo o de los defaults de `0082`; el
  formulario no inventa límites.
- Sin daemon, protocolo, hooks, configuración global, archivos nuevos ni
  llamada a modelo.

## Tests

- `memory_inject.rs` pasa de 4 a 6: `preview` distingue deshabilitado, store
  vacío y listo; la etiqueta muestra `1 entrada`, no filtra título, cuerpo ni
  ruta; presupuesto cero queda deshabilitado y un store ilegible se reduce a
  `Error` sin causa.
- Los contratos de `with_memory` siguen igual: la refactorización mantiene el
  mismo texto y los mismos rechazos.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all.ps1` en verde (`OK targets: 105`,
  `Failed targets: 0`).

## Verificación (Windows, 2026-11-30)

- PTY real con un store que contenía `Usar sysinfo`, perfil por defecto (1200
  caracteres) y `harpe mux --memory-dir`. Al pulsar `n`, el formulario mostró
  `memoria: 1 entrada · 119/1200 caracteres · se inyectará`, con `comando`,
  `cwd`, la pista de `Tab` y `Enter crea · Esc vuelve` en su sitio.
- `Esc` volvió a la lista y `Prefijo+d` desadjuntó. El daemon privado, la
  terminal y el directorio aislado bajo `target/` quedaron cerrados y borrados.

## Consecuencias

- El formulario explica la inyección sin abrir una superficie nueva de lectura;
  cualquier cambio de presupuesto se refleja al reabrir.
- Un futuro «ver digest» debe ser una decisión explícita y acotada, no una
  ampliación silenciosa de esta línea.
- `0085` no reescribe `0082`: el resumen usa el mismo `memory_prompt` que la
  inyección real.
