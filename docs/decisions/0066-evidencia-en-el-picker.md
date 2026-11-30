# 0066 — Evidencia visible en el picker del mux

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `d5bfc03`

## Contexto

`0065` hizo que el picker filtrara por estado, flujo, paso, revisión,
anotaciones y delegación, pero la fila seguía mostrando sólo el id completo, el
comando y un icono de estado. Quien escribía `rev:alto a:alto d:valio` veía
filas coincidentes sin ninguna señal de por qué coincidían, y el id de 36
caracteres empujaba el comando fuera del ancho del overlay.

## Decisión

1. **La fila muestra la evidencia que el filtro consulta.** Antes del comando
   aparecen, en este orden: el icono del detector, `rev:<nivel>` cuando la
   revisión está lista, `a:<n>` cuando hay anotaciones, `d:<n>` cuando hay
   traza y `p:<paso>` siempre. `a:` sigue el mismo contador que el título del
   panel y respeta `--severity high` (alto + medio). `rev:` sólo aparece con un
   nivel listo; los estados callados (`sin candidatos`, `sin anotaciones`,
   `sin delegaciones`, `off`, error) no inventan un marker. Notas, rutas,
   tokens y hashes nunca se copian.
2. **El id se acorta y los markers van primero.** La fila usa los primeros
   ocho caracteres del id, como los títulos del mux, y coloca la evidencia
   antes del comando. Si el overlay es angosto, se recorta el comando, no el
   motivo por el que la fila pasó el filtro. La selección y el cursor siguen
   usando el id completo por dentro.
3. **`--plain` sigue siendo tmux puro.** Oculta el icono de estado y todos los
   markers; la fila queda como `id corto · comando`. El filtro de `0065`
   continúa funcionando en ese modo, porque es un control de cliente.
4. **Sin teclas ni protocolo nuevos.** No cambia el daemon, el protocolo, los
   atajos, el orden de las filas ni la barra lateral. `harpe agents` conserva
   su propio formato y sus estilos; el picker sólo reutiliza las funciones de
   marker ya cribadas (`review`, `annotations`, `trace`, `workflow`).

## Alcance explícito

- Un panel `off` muestra sólo `p:<paso>` (degradado a `continuar`), igual que
  el título del mux en `0032`; no muestra `rev:off`, `a:off` ni `d:off`.
- La revisión se muestra sólo si está `Ready`; un candidato ausente o roto se
  explica en el detalle de `harpe agents`, no en la fila del picker.
- `d:<n>` cuenta eventos de la traza, no veredictos; el veredicto se consulta
  con `d:valio` o `d:no valió`, como en `0038` y `0063`.
- `--severity high` extiende `0040` al picker: el título del panel y la fila
  del picker cuentan `alto` + `medio`; `harpe agents`, `workflow state`, el
  perfil y el archivo de hallazgos conservan los tres niveles.
- No se añade ordenación por aviso, creación de sesiones ni negación de
  cláusulas; son piezas separadas.

## Tests

- `picker_filter.rs` pasa de 10 a 13 contratos. Los nuevos comprueban la línea
  completa con `rev:alto a:2 d:1 p:verificar`, el contador `a:1` con
  `--severity high`, la fila `off` sin `rev:`/`a:`/`d:`, el modo `--plain` y el
  id largo acortado a ocho caracteres con los markers antes del comando.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all.ps1` en verde (`OK targets: 102`,
  `Failed targets: 0`).

## Verificación (Windows, 2026-11-30)

- PTY real con un daemon privado, tres sesiones `cmd.exe` y el mismo perfil
  mixto de `0065` (proyecto `minimo`; paneles `equilibrado`, `equilibrado` y
  `off`), `review-findings.json` con un hallazgo `alto` y otro `bajo`, y
  `delegations.jsonl` con un `apply` y un veredicto `valio`.
- Con el picker abierto, las dos filas `equilibrado` mostraron
  `+ rev:alto a:2 d:2 p:continuar` antes del comando y la fila `off` sólo
  `+ p:continuar`.
- Con `--severity high`, las filas mostraron `a:1`; en `--plain` quedaron
  `id corto · comando`, sin estado ni markers. El filtro `/rev:alto` siguió
  dando `?1/2` en `--plain`.
- `Prefijo+d` desadjuntó. El daemon privado, la terminal de verificación y el
  directorio aislado bajo `target/` quedaron cerrados y borrados.

## Consecuencias

- `PickerEntry::body_line` es la única composición de la fila; el renderizador
  le pasa `plain` y `--severity`. Cualquier marker nuevo debe entrar ahí y en
  las funciones cribadas existentes, no en el bucle de dibujo.
- `review::marker` centraliza `rev:<nivel>`; la barra lateral conserva su
  formato con estilos, pero ambos leen el mismo nivel.
- El id corto es sólo presentación: `PickerEntry.id`, la selección, el filtro
  y la confirmación siguen usando el id completo y ningún token cambia.
- `0066` no reescribe `0065`: el filtro sigue siendo el de la barra lateral y
  esta pieza sólo hace visible su evidencia.
