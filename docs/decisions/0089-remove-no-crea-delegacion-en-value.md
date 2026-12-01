# 0089 — `remove` no crea una delegación en `value`

Fecha: 2026-12-01
Estado: implementado; verificado y commiteado en `22f367e`

## Contexto

`0030` define `value` como informe de sólo lectura que agrupa `apply`/`launch`
por `(worktree, candidato SHA-256)`. `delegate remove` audita una línea con
`worktree`, `approved` y fecha, sin candidato: cae en la clave `worktree\0`, crea
un grupo nuevo sin motivo, sin costo y sin veredicto, y suma uno a `delegations`
y otro a `pending` por cada retirada. El fallo salió al proponer la `0088`; se
separa porque cambia números publicados y el `69` no toca `value`.

## Decisión

1. **Descartar las líneas `remove` antes de agrupar.** En `value`, una línea con
   `action == "remove"` se ignora antes de construir la clave: no crea grupo ni
   aporta a ninguno.
2. **El retiro no se atribuye a un par.** `remove` no lleva candidato y un
   worktree pudo haber tenido dos. `value` mide veredictos, no vigencia; `list`
   es la vista de qué sigue abierto.
3. **`pending` conserva el significado de `0030`:** "sin veredicto", no
   "abierto". Una delegación retirada sin veredicto sigue pendiente y el
   veredicto aún puede registrarse: `record` busca la línea `apply`/`launch`, no
   el directorio.
4. **Sin campos nuevos ni cambio de esquema.** `harpe-delegate-value/v1` sigue
   igual; sólo bajan los conteos. `by_reason` deja de tener una fila
   `sin motivo` causada por retiros, y `ratio`, `measured`, `files` y `bytes` no
   cambian.
5. **Un `remove` huérfano se ignora en silencio.** Si el audit se rotó o la
   línea se escribió a mano, no se inventa una fila ni se emite un aviso; la
   anomalía se ve en `list`.
6. **Sin tocar el resto.** Sin daemon, protocolo, hooks, configuración global,
   dependencias ni modelo; `remove`, `list` y `trace` no se modifican.

## Alcance explícito

- No se toca `remove`: sigue auditando y borrando igual.
- No se añaden `retiradas` ni `cerradas` a `value`: cambiaría la semántica de
  `pending` y el esquema.
- No se reescriben ni se migran líneas del audit.
- No se cambia la proporción ni el costo medido.

## Tests

- `crates/harpe-delegate/tests/value.rs` pasa de 6 a 7 con
  `a_remove_line_never_counts_as_a_pending_delegation`: `apply` (2 archivos,
  12 bytes, motivo `explorar`) más `remove` → `delegations = 1`,
  `pending = 1`, `by_reason = [explorar]` (sin `sin motivo`), `files = 2`,
  `bytes = 12` y `warnings` vacío.
- `list.rs` 5/5 y `delegate_list.rs` 3/3 sin regresión; sin archivos nuevos, así
  que `verify-all` sigue en 108 targets.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all` en verde: `OK targets: 108`,
  `Failed targets: 0`.

## Verificación (Windows, 2026-12-01)

- `fmt --all -- --check` limpio, `clippy --workspace --all-targets -- -D warnings`
  sin avisos, `build --release` OK y `verify-all` con `OK targets: 108` /
  `Failed targets: 0`.
- Repo aislado con `apply --path README.md`: `value` → `delegations: 1`,
  `pending: 1`, `by_reason: [explorar]`, `files: 1`, `bytes: 28`,
  `ratio: null`. Tras `remove --approve`, los números son idénticos y no aparece
  ninguna fila `sin motivo` (antes daba 2/2 y un motivo extra). `outcome valio`
  tras el retiro → `measured: 1`, `pending: 0`, `ratio: 1.0`: el veredicto sigue
  siendo registrable.
- Sólo lectura comprobada: la foto de `.harpe` antes y después de cada `value`
  es idéntica en las 3 comprobaciones. Un audit con una sola línea `remove` →
  `delegations: 0`, `pending: 0`, `by_reason: []`. `list` sigue mostrando
  `ausente` y `trace` conserva el cierre.
- Nota de forma repetida: las opciones globales van antes del subcomando
  (`harpe delegate --dir .harpe value`).

## Consecuencias

- `delegations` y `pending` dejan de crecer con cada retirada.
- Un retiro deliberado y un worktree perdido no se distinguen en `value`; la
  diferencia queda en `trace` y `list`.
- "Abiertas vs retiradas" dentro de `value` sería un cambio de esquema y de
  semántica de `pending`, y necesita una decisión propia.
