# 0097 — Veredicto desde el mux

Fecha: 2026-12-01
Estado: implementado; verificado y commiteado en `0d794ec`

## Contexto

`0030` cerró el valor de la delegación con un veredicto humano (`valio`,
`no_valio`, `incierto`) y una nota acotada, guardados en el mismo
`.harpe/delegations.jsonl` que usan `apply` y `launch`. Pero el veredicto sólo se
podía escribir desde la CLI
(`harpe delegate outcome --worktree ... --verdict ... --note ...`). En el mux,
donde se ve y se juzga el panel, no había forma:
había que copiar la ruta, abrir otra terminal y recordar el motivo. `0096`
expuso `worktree`; faltaba el repo para saber en qué `.harpe` escribir.

## Decisión

1. **`SessionInfo` gana `repo: Option<PathBuf>`** con `#[serde(default)]`: es
   `Some` para un delegado (el `Delegation.repo` de `0096`) y `None` para un
   humano. Es aditivo y no expone token, nota ni handoff.
2. **`V` en el picker sobre la fila delegada enfocada**, con el filtro cerrado.
   El mux resuelve `worktree` y `repo` de `infos`; si falta alguno, avisa
   `worktree desconocido; usa harpe delegate outcome` y no abre nada. Sobre una
   fila humana no hace nada.
3. **Modal de dos pasos, sin escribir hasta el final.** Primero
   `¿valió? 1 valió · 2 no valió · 3 incierto · Esc vuelve`; después
   `nota (N/200): …` con `Enter registra · Esc vuelve`. La nota es obligatoria,
   de hasta 200 caracteres, sin controles y con el mismo heurístico de secretos
   que `record`; un error se muestra dentro del modal sin repetir la nota. Sin
   valor por defecto ni veredicto automático.
4. **Se registra con `harpe_delegate::record`.** La llamada es
   `record(dir, worktree, None, verdict, note)` con `dir = repo/.harpe` y
   `candidate: None`, que toma el último `apply`/`launch` del worktree; la CLI
   conserva `--candidate`. Es escritura local del audit, sin método de daemon
   nuevo.
5. **Con `Ok`** se cierra el picker y el toast muestra `resultado: valió` (o
   `no valió`/`incierto`). **Con `Err`** el modal sigue abierto con el mensaje
   acotado y la nota para corregir; `Esc` cancela sin escribir. Durante la
   verificación apareció un fallo aquí: el evento `RecordOutcome` se emitía sin
   el id de la fila y el modal se limpiaba antes de recibir el resultado; se
   corrigió emitiendo `RecordOutcome { id, verdict, note }` con el id de la fila
   y manteniendo el modal abierto hasta el `Ok`, que es lo que fija el test.
6. **La ayuda del mux gana `V valora`.** La línea `en picker` pasa a
   `/ filtra · - excluye · D delega · b · V valora` (61 caracteres, cabe en
   64); `harpe keys --view mux` la imprime igual. El pie del picker no cambia.
7. **Sin cambios en el resto.** No se tocan `value`, `list`, `trace` ni
   `outcome`; sin historial, persistencia de la nota ni portapapeles; sin
   daemon nuevo, hooks, configuración global ni modelo.

## Alcance explícito

- No se registra un veredicto sin nota ni para una sesión humana.
- No se inventa ni infiere el veredicto; la persona elige 1, 2 o 3.
- No se edita ni sobrescribe un resultado existente: `record` rechaza el
  duplicado y el modal lo muestra.
- No se expone token, nota ni handoff en `session.list`; sólo `repo` y
  `worktree`.
- No se cambia el candidato ni el hash; la CLI sigue siendo la vía exacta para
  un worktree con dos candidatos.
- No se agrega un método de daemon ni se mueve el registro al servidor.
- No se copia la ruta ni la nota al portapapeles.

## Tests

- `crates/harpe-tui/tests/picker_filter.rs` pasa de 50 a 52 con
  `v_asks_for_an_outcome_only_on_a_delegated_row` (Outcome en una delegada, nada
  en una humana, título `Resultado · <id>`) y
  `outcome_modal_takes_a_verdict_then_a_note` (1 → nota, edición y Backspace,
  Enter emite `RecordOutcome { id, verdict, note }` con el id de la fila, Esc
  cancela, una nota vacía no emite y deja error). El test fija el id porque el
  fallo previo emitía el evento sin él.
- `mux_run.rs`: `outcome_target_needs_the_worktree_and_repo_of_a_delegated_panel`
  (delegado con ambos; humano o delegado sin worktree → `None`). La lib de
  `harpe-tui` pasa de 36 a 37.
- `delegated_panel.rs` sigue en 5: el contrato de `session.list` añade `repo`
  (delegado igual al repo del sandbox, humano `null`).
- `keys_cli` 3 con la aguja `V valora`; `help_overlay` 6; `delegation_handoff`
  4; `tabs` 8; `tab_management` 14. Sin archivos nuevos: `OK targets: 109`.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all` en verde.

## Verificación (Windows, 2026-12-01)

- Antes: `value` → `delegations: 1`, `pending: 1`, `ratio: null`. `V` → `1` →
  nota `encontro la causa del fallo` (27/200) → `Enter` → picker cerrado y aviso
  `resultado: valió`. Después: `valio: 1`, `pending: 0`, `ratio: 1.0`;
  `list --text` → `con resultado · valió`; el audit tiene la línea `outcome` con
  veredicto y nota.
- B con `2` y C con `3`: avisos `resultado: no valió` e `incierto`; `value` →
  `delegations: 4`, `pending: 1`, `valio: 1`, `no_valio: 1`, `incierto: 1`,
  `ratio: 0.5`.
- Errores: nota vacía → `la nota no puede estar vacía`; nota
  `API_KEY=secreto` → error de secreto sin eco; repetir `V` → error de
  duplicado con el modal abierto y la nota visible; `Esc` no escribe.
- `V` sobre una humana no hace nada. Reinicio del mux con `--token`: `V` sigue
  registrando. Un panel de OTRO repo escribe el `outcome` en
  `otro-repo/.harpe/delegations.jsonl`, no en el del mux.
- `b` después de `V` retira el worktree y conserva el resultado
  (`ausente · no valió`); `x` cierra sin retirar y la fila sigue
  `con resultado · incierto`.
- A 80 columnas el modal cabe (pregunta, nota y pie
  `Enter registra · Esc vuelve`).
- Nota de entorno: el envío de PTY perdió la `ó` de una nota en la primera
  prueba (artefacto del harness, no del picker); se usaron notas sin acentos.

## Consecuencias

- El circuito de valor se cierra donde se ve el resultado: el mux registra el
  veredicto sin salir y sin copiar rutas.
- `value` deja de acumular pendientes que ya se habían juzgado; la proporción se
  acerca a la decisión real.
- `session.list` gana dos rutas aditivas (`worktree` y `repo`) para acciones del
  cliente; siguen fuera de la barra lateral, el picker y `harpe agents` como
  datos de fila.
- El veredicto sigue siendo humano y con nota obligatoria; el mux no inventa ni
  completa nada.
- Un worktree con dos candidatos usa el último par; `outcome --candidate` sigue
  siendo la vía exacta.
- La CLI y el mux escriben el mismo audit y comparten el mismo filtro de
  secretos.
