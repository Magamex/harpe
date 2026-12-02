# 0107 — Retirar filas vivas del inventario

Fecha: 2026-12-01
Estado: implementado; verificado y commiteado en `6bf22f3`

## Contexto

`0102` hizo accionable el inventario sólo para las filas sin panel: `b` abre
`Retirar del inventario` y, tras `y/N`, llama al `remove` local. Una fila con
panel se rechazaba con
`panel vivo <id8>; usa harpe server retire <id> --token <token>`; el operador
tenía que salir del inventario y usar `b` en la lista de sesiones, que sí conoce
el token.

`0106` agregó el filtro, así que encontrar la fila viva es rápido; faltaba que la
acción estuviera ahí. El daemon ya tiene `session.retire` (`0096`): cierra el PTY
y borra el worktree con el mismo motor, con token y `approve`. El mux ya guarda
`id → token` y `session.list` da `worktree` y `repo`. El caso sin token no tiene
solución desde este mux: el daemon lo exige y la sesión de otro mux no está en la
lista adjuntable.

## Decisión

1. **`b` en el inventario resuelve la fila contra `session.list`:** busca
   sesiones delegadas vivas cuyo `worktree` coincida por `path_key`. El
   resultado es sin panel, un panel con token, un panel sin token o varias
   sesiones sobre la ruta.
2. **Sin panel, el flujo de `0102` no cambia:** modal `no tiene panel`, `remove`
   local con comprobación fresca y motor auditado.
3. **Un panel con token usa el mismo modal**, con
   `¿retirar <nombre>? · cierra el panel <id8> y borra el worktree`, estado, ruta
   completa envuelta (`0092`) y pie `y retira · n/Esc vuelve`. El título sigue
   siendo `Retirar del inventario`.
4. **Con `y`, el daemon hace el trabajo:** antes de actuar se relee
   `session.list`; si aparece otra sesión viva sobre la misma ruta además de la
   enfocada, se cancela con `varias sesiones vivas sobre esa ruta; no se retira`;
   si la enfocada ya no está, se informa y se recarga. Si sigue siendo la única,
   se llama a `session.retire {id, token, approve: true}`.
5. **Con `Ok` o con `closed: true`:** se quita la sesión del árbol de panes, el
   token, la traza y el mapa de `infos`; se refrescan picker e inventario (la
   fila pasa a `ausente` o desaparece) y el pie muestra `retirada: <nombre>`. Si
   el daemon devuelve error sin cerrar, no se toca nada y el pie muestra la
   causa (con `i` detalle de `0104`). Si cerró pero no pudo borrar, el panel
   queda fuera, el worktree queda en disco y la fila recargada se retira después
   con `b` (sin panel) o con `delegate prune` si falta el directorio.
6. **Un panel sin token no abre modal:** se muestra
   `panel vivo <id8>; usa harpe server retire <id> --token <token>` en el pie; `i`
   enseña el comando completo. No se inventa ni se pide un token.
7. **Varias sesiones sobre la ruta:** se rechaza en el `b` y también en la
   comprobación fresca del `y`; no se elige una por orden.
8. **`b` no cambia de tecla;** el filtro de `0106` y el detalle de `0104` siguen
   igual; no hay daemon, protocolo, modelo, hooks ni configuración global nuevos.

## Alcance explícito

- No se retira una fila viva sin token; sólo se avisa con el comando exacto.
- No se busca el token en disco ni se pide por teclado; el mapa en memoria es la
  única fuente.
- No se elige entre dos sesiones vivas sobre la misma ruta; se rechaza.
- No se toca `session.retire`, `session.list` ni el daemon; se reutiliza el
  método de `0096`.
- No se registra `outcome` al retirar; el veredicto sigue siendo `V` antes o la
  CLI después.
- No se retira una fila `sin ruta`.
- No se persiste el token ni el mapeo.
- Sin modelo, hooks, configuración global ni dependencias nuevas.

## Tests

- `crates/harpe-tui/tests/picker_filter.rs` pasa de 60 a 61 con
  `the_live_inventory_confirmation_names_the_panel_and_confirms_with_its_session`:
  con sesión viva, `begin_inventory_retire` deja `session: Some(id)` y el
  título; `y` emite `InventoryRetireConfirmed` con ruta y sesión; `n`/`Esc`
  cancelan; sin sesión sigue `session: None` y el texto `no tiene panel`. Los
  tests de `0102` se ajustaron al campo `session`.
- `mux_run.rs`: `inventario_retire_plan_distinguishes_live_panels_and_ambiguity`
  (lib de `harpe-tui` de 39 a 40): `SinPanel`, `Vivo{id, token}`,
  `SinToken{id}`, `Ambiguo` con dos; una humana o una fila sin `worktree` no
  cuenta.
- `delegated_panel` 5 (el daemon no cambia), `delegate` 24, `value` 7, `list` 5,
  `delegate_prune` 2, `delegate_list` 3, `keys_cli` 3 y `help_overlay` 6.
  `OK targets: 110`.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all` en verde.

## Verificación (Windows, 2026-12-01)

- 5 filas (p1 con token, p2 sin token, p3 y p4 en la misma ruta, p5 con token y
  una aplicada sin panel):
  - `b` en p1 → `¿retirar repo-harpe-1? · cierra el panel 9ba01756 y borra el worktree`,
    estado y ruta; `n` no toca nada.
  - Con filtro `repo-harpe-1` (1/5), `b` y `y` → `retirada: repo-harpe-1`: la
    sesión sale de `session.list`, el worktree se borra, la fila recargada queda
    `ausente` y `git worktree list` limpio.
  - p2 sin token →
    `panel vivo 89237554; usa harpe server retire 89237554-… --token <token>`;
    `i` muestra el comando completo; no hay modal ni cierre.
  - p3 y p4 → `varias sesiones vivas sobre esa ruta; no se retira`; ninguna se
    retira.
  - Carrera: con el modal de p5 abierto se creó otra sesión sobre su worktree y
    `y` canceló con el aviso; p5 siguió viva y el worktree intacto.
  - p5 con directorio sin `.git` y con contenido: `y` →
    `panel cerrado; repo-harpe-5 queda en disco: …`; el panel quedó fuera y la
    fila recargada `ausente`; `b` después → `no se retiró: …` (flujo de `0102`).
  - Una fila sin panel sigue con `no tiene panel`.
- Un panel sin token y una ruta ambigua nunca se tocan; el cierre con token usa
  `session.retire` con la comprobación fresca.

## Consecuencias

- El inventario completa su acción: las filas vivas con token se retiran ahí,
  con cierre y borrado en el daemon, sin salir del picker.
- Las filas sin token no pierden información: el aviso con el comando exacto y
  el detalle de `0104` son la salida; el mux no inventa credenciales.
- La ambigüedad se rechaza en los dos momentos; una carrera no puede borrar el
  worktree de otra sesión.
- El `b` de la lista de sesiones sigue siendo el camino para paneles que este mux
  no puede ver o cuando el operador prefiere la lista.
- El daemon no gana método ni campo; `session.retire` y `session.list` bastan.
- Retirar sin token exigiría decidir cómo se obtiene la credencial; sería otra
  pieza.
