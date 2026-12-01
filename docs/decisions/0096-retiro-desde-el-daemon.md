# 0096 — El retiro lo hace el daemon

Fecha: 2026-12-01
Estado: implementado; verificado y commiteado en `79b8c48`

## Contexto

`0091` retira desde el mux en dos pasos locales: cierra el panel con
`session.close` y después llama a `harpe_delegate::remove` sobre una ruta que
recuerda en un mapa en memoria. Funcionaba mientras el mux vivía, pero:

- al reiniciar el mux el mapa se perdía y `b` contestaba `worktree desconocido`
  aunque el operador tuviera el token;
- la CLI `delegate remove --approve` no consulta las sesiones, así que podía
  borrar el directorio de un panel delegado vivo;
- el cliente duplicaba una operación destructiva que el daemon puede hacer con
  su propia información: token, `Delegation`, worktree y auditoría.

`session.list` marcaba `delegated: true` pero no exponía el worktree.

## Decisión

1. **`session.list` expone `worktree: Option<PathBuf>` sólo para delegados**
   (`Some` el de `Delegation`, `None` para humanos), con `#[serde(default)]`;
   es aditivo y no incluye token, nota ni handoff. La barra lateral y el picker
   no lo muestran; sólo la confirmación de retiro.
2. **`Delegation` gana `repo: PathBuf`**, copiado del request en
   `create_delegated`; el repo ya viajaba en `session.delegate`.
3. **`session.retire {id, token, approve}`** exige `require_approval`, toma la
   `Delegation`, cierra la sesión y llama a
   `harpe_delegate::remove(&repo, &repo/.harpe, &worktree, true)`; devuelve el
   worktree y `audit_path`. Si el borrado falla, el panel queda cerrado, el
   worktree queda y el error vuelve con `closed:true`; no hay estado intermedio
   silencioso.
4. **Un panel humano no se retira.** Devuelve
   `no es un panel delegado; usa session.close`, y un segundo retiro del mismo
   id falla. Un id desconocido también da `closed:false`.
5. **La CLI gana `harpe server retire <id> --token <token> --approve`** por el
   pipe, con el id POSICIONAL igual que `server close` (no `--id`).
6. **El mux deja de duplicar el retiro:** `b` llama a `retire` con id y token, y
   la confirmación toma la ruta de `infos[id].worktree`. El mapa `Delegated`
   desaparece; el de tokens se conserva. Así `b` funciona tras reiniciar el mux
   con `--token`, y la ruta confirmada es la que el daemon borra.
7. **Protocolo aditivo.** Un cliente viejo sigue leyendo `session.list` y usando
   `session.close`; no cambia el formato del audit ni de `delegate list` o
   `trace`. La arista `harpe-server → harpe-delegate` no agranda el binario
   único, que ya la enlazaba por `harpe-tui`. Sin daemon nuevo, hooks,
   configuración global ni modelo.

## Alcance explícito

- No se retira una sesión humana ni un id sin `Delegation`.
- No se retira sin token y `--approve`; el daemon no acepta una ruta del
  cliente.
- No se persiste el mapa id→worktree: la fuente es la entrada del daemon.
- No se toca `delegate remove`, `list`, `value`, `trace` ni el mapa de tokens del
  mux.
- No se muestra el worktree en la barra lateral, el picker ni `harpe agents`;
  sólo en la confirmación y en el JSON de `session.list`.
- No se agrega `outcome` desde el mux: es otra decisión.
- Sin cambios en creación de paneles, handoff, profundidad ni límites.

## Tests

- `crates/harpe-tui/tests/delegated_panel.rs` pasa de 4 a 5 con
  `retiring_a_delegated_panel_closes_it_and_removes_its_worktree`:
  `session.list` da `worktree` al delegado y `null` al humano; sin token falla;
  con token pero sin approve falla; con ambos cierra, borra el directorio, deja
  `"action":"remove"` en el audit y el padre sigue vivo; un segundo retiro
  falla; un id inexistente devuelve `closed:false`. El `Sandbox` usa ahora un
  repo git y un worktree reales, porque `harpe_delegate::remove` ejecuta
  `git worktree remove --force`.
- La lib de `harpe-server` pasa de 10 a 11 con
  `retire_refuses_a_human_session_without_touching_it`.
- `mux_run` usa `SessionInfo` en los unitarios del retiro; el test del
  `Delegated` se sustituyó por
  `the_retire_confirmation_uses_the_program_and_the_session_worktree`.
- `picker_filter` 50, `keys_cli` 3, `tabs` 8, `tab_management` 14; sin archivos
  nuevos: `OK targets: 109`.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all` en verde.

## Verificación (Windows, 2026-12-01)

- `session.list`: el delegado muestra `"worktree": "...\\repo-harpe-panel-a"` y
  el humano `"worktree": null`.
- Reinicio del mux con `--token`: `b` muestra `¿retirar 9e4d3641? y/N`, el
  PROGRAMA (`cmd.exe`, no la línea inyectada) y la ruta completa; `y` → aviso
  `retirada: repo-harpe-panel-a`, `list` lo da `ausente`, `trace` conserva
  `aplicar`, `lanzar` y `cerrar`, el audit registra `remove` y el worktree sale
  del disco.
- CLI: `harpe server retire --pipe <pipe> <id> --token <t> --approve` devuelve
  `{"ok":true,"worktree":…,"audit_path":…}`;
  sin token da el error `este panel delegado requiere token`; sin `--approve`,
  un error de aprobación; un id desconocido → `{"ok":false,"closed":false,…}`.
- Humano → `{"ok":false,"closed":false,…}` y la sesión sigue viva; un segundo
  retiro del mismo id falla.
- Fallo de borrado (proceso externo con cwd dentro del worktree) →
  `{"ok":false,"closed":true,"error":"git worktree remove falló: … Permission denied"}`;
  el panel queda cerrado y el directorio sigue en disco.
- `x` sobre un delegado con token cierra sin borrar; `delegate remove --approve`
  sobre un worktree sin panel lo retira.
- Compatibilidad: un JSON de `session.list` sin `worktree` deserializa a `None`.

## Consecuencias

- Retirar un panel delegado deja de depender de la memoria del mux: con el
  token funciona tras reiniciar, y la ruta confirmada es la que el daemon borra.
- El daemon es la única puerta segura para borrar el worktree de un panel vivo;
  `delegate remove` queda para worktrees sin panel.
- `SessionInfo` gana un campo aditivo con la única ruta necesaria para una
  acción destructiva; no aparece en las vistas de supervisión.
- La operación mantiene el orden cerrar→borrar; un fallo de borrado se reporta y
  no se reintenta solo.
- El mapa en memoria de `0091` desaparece; registrar el veredicto desde el mux
  sigue pendiente y ahora podría usar el worktree expuesto.

## Límites documentados

- `harpe server retire` toma el id posicional, como `server close`.
- Si `git worktree remove` falla a medias puede quedar un directorio vacío sin
  `.git` que `delegate remove` ya no acepta, porque exige `.git`: el panel queda
  cerrado, el error se informa y el directorio se borra a mano.
- La confirmación de `b` muestra el programa (primer token del comando), no la
  línea original: tras reiniciar el mux ese dato no existe y el handoff sigue
  prohibido en el modal (`0087`/`0091`).
