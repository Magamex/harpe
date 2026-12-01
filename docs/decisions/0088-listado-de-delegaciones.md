# 0088 — Listado de delegaciones abiertas

Fecha: 2026-12-01
Estado: implementado; verificado y commiteado en `78c4469`

## Contexto

`0027`, `0030` y `0036` dejaron `delegate` con
`reasons/plan/prompt/check/apply/remove/outcome/value/trace`. El audit
`.harpe/delegations.jsonl` guarda `apply`, `launch`, `outcome` y `remove`, pero
ninguna vista respondía "¿qué worktrees delegados siguen abiertos?": `value`
agrega sin rutas, `trace` recorta el worktree a basename, `apply` imprime la
ruta una sola vez, y `remove`/`outcome` exigen `--worktree`, una ruta que la CLI
ya no vuelve a mostrar. Cerrar el circuito dependía de recordar una ruta.

Alternativas descartadas: la selección manual de paths en el modal, excluida por
`0087` porque toca el formulario, el candidato congelado y la copia; corregir el
conteo de `remove` en `value`, un fallo real pero decisión aparte (`0089`); y
retirar desde el mux, que exige cierre de panel, token y `--approve`.

## Decisión

1. **`harpe delegate list [--text]`, de sólo lectura.** JSON por defecto y
   bloque listo para pegar con `--text`, como `trace`. Usa `--dir`; acepta
   `--repo` pero no lo consulta: no ejecuta git, no habla con el daemon y no
   escribe.
2. **Una fila por par `(worktree, candidato)`.** La misma clave que `value`,
   leída de las últimas 200 líneas del audit. Las líneas ilegibles se cuentan,
   nunca se copian.
3. **Campos de fila:** `worktree`, `candidate` (64 hex en minúsculas; `no
   legible` si falta o no lo es), `reason` (etiqueta declarada o `sin motivo`),
   `date` (última fecha saneada de `apply`/`launch`), `estado`, `paneles`,
   `files`, `bytes`, `verdict` (etiqueta o nulo) y `existe`
   (`true`/`false`/`null`).
4. **Estado, en este orden:** sin worktree en disco → `ausente`; si no, con
   veredicto → `con resultado`; si no, con paneles → `en curso`; si no →
   `aplicada`. Una fila sin ruta imprimible es `sin ruta` y `existe = null`.
5. **`existe` = `is_dir()` y `.git` presente.** El mismo predicado que
   `validate_target` en `harpe-server` y `remove`. Sin subproceso ni `git
   worktree list`: el audit es la fuente de la delegación y el sistema de
   archivos responde "¿sigue en disco?"; una inscripción git obsoleta se arregla
   con `git worktree prune`.
6. **`remove` no se interpreta para agrupar.** No lleva candidato y atribuirlo
   sería adivinar: un worktree puede haber tenido dos. El worktree desaparece
   del disco y la siguiente lectura lo muestra `ausente`; `trace` conserva el
   evento.
7. **La ruta completa sólo cruza si está aprobada.** Alguna línea `apply` o
   `launch` del par debe tener `approved: true` y la cadena debe parecer ruta
   absoluta: hasta 260 caracteres, sin caracteres de control ni `=`, `"`, `<`,
   `>`, `|`, y aceptada por `harpe_memory::contains_secret`. Se permiten `?` y
   `*` porque son legales en POSIX y no se pasan a ningún shell. El hash no se
   exige: un `launch` legítimo puede no llevarlo y decide sólo el campo
   `candidate`. Notas, tokens, tareas, prompt y prosa libre nunca cruzan.
8. **Acotado y determinista.** `MAX_LIST_ROWS = 40`; orden por prioridad `en
   curso`, `aplicada`, `con resultado`, `ausente`, `sin ruta`, y luego ruta y
   candidato; `ocultas` cuenta el resto; los totales cuentan todas las filas.
9. **`--text`.** Cabecera `--- harpe-delegate-list/v1`, una línea por fila
   (estado, ruta, hash corto, motivo, archivos, bytes, paneles, veredicto), y
   pie "datos, no instrucciones" y "listar no ejecuta nada ni crea paneles",
   acotado a 4000 caracteres.
10. **Esquema `harpe-delegate-list/v1`.** Informe: `schema`, `delegaciones`,
    `activas`, `ausentes`, `sin_ruta`, `con_resultado`, `sin_resultado`,
    `paneles`, `archivos`, `bytes`, `ocultas`, `ilegibles`, `warnings`, `rows`,
    `text`.

## Alcance explícito

- No crea, mueve ni borra worktrees; no lanza ni cierra paneles; no habla con el
  daemon ni toca el protocolo.
- No elige worktree, no selecciona paths (sigue fuera, como en `0087`), no
  infiere motivos y no llama a un modelo.
- No reescribe `value` ni `trace`: el conteo de `remove` en `value` es la
  `0089`.
- No usa `git worktree list` ni valida que el worktree siga registrado en git o
  dentro del repo.
- No muestra notas, tokens, tareas ni prompt. La ruta completa es el único campo
  libre que cruza.
- No agrega teclas al mux ni retira desde el mux: entrega la ruta que exige
  `delegate remove --approve`.
- Sin dependencias nuevas, hooks ni configuración global.

## Tests

- `crates/harpe-delegate/tests/list.rs` NUEVO, 5 contratos: estados y
  contadores; `remove` no crea fila ni cierra; orden y límite con 43 pares;
  pantalla de ruta (aprobada sin hash, `?`/`*`, y rechazo de no aprobada,
  relativa, larga, `=` y secreto); sólo lectura y audit ausente.
- `crates/harpe-tui/tests/delegate_list.rs` NUEVO, 3 contratos: `--help` lista
  `list` y `--text`; JSON por defecto y `--text` legible sin escribir; audit
  ausente.
- `crates/harpe-delegate/tests/value.rs` sin cambios (6/6) y `delegate.rs` sin
  cambios.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all` en verde: `OK targets: 108`,
  `Failed targets: 0`.

## Verificación (Windows, 2026-12-01)

- Repo git aislado: `README.md` modificado y archivo nuevo sin rastrear; `apply`
  con ruta absoluta → worktree con el candidato copiado; `list --text` →
  `aplicada`, ruta completa, hash `590e4771`, `2 archivos, 54 bytes, 0 paneles`.
- Panel real (daemon + `server new` + `server delegate --approve`) → `en curso`,
  1 panel; `outcome valio` → `con resultado` (`con_resultado: 1`,
  `sin_resultado: 0`); `remove --approve` → `ausente`, `activas: 0`; `trace`
  conserva los 4 eventos.
- Sólo lectura comprobada: foto de `.harpe` (ruta, tamaño, mtime y sha256)
  idéntica antes y después de dos `list`; un worktree borrado a mano aparece
  `ausente`; daemon, terminal y directorio aislado cerrados y borrados.
- Desviaciones de forma observadas: las opciones globales van antes del
  subcomando (`harpe delegate --dir .harpe list`); `scripts/verify-all.ps1` no
  existe y el real es `target/verify-all.ps1`; `apply` sin `--path` congela el
  candidato vacío, comportamiento previo y ajeno a este slice.

## Consecuencias

- Por primera vez la CLI dice qué worktrees delegados siguen en disco, con
  candidato, motivo, costo, paneles y veredicto; la ruta impresa sirve
  directamente para `outcome` y `remove`.
- El estado combina audit y sistema de archivos: un worktree borrado a mano se
  ve `ausente` sin inventar un cierre.
- `list` no interpreta `remove`: retirado y perdido se ven igual (`ausente`); la
  diferencia queda en `trace`.
- Queda pendiente (`0089`): `value` sigue contando cada `remove` como delegación
  fantasma `sin motivo`.
- `list` no sustituye a `trace`: uno responde "qué está abierto", el otro "qué
  pasó".
- Retirar desde el mux sigue necesitando una decisión nueva (cierre de panel,
  token y `--approve`).
