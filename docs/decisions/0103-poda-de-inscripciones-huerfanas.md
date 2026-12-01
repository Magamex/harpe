# 0103 — Poda de inscripciones huérfanas

Fecha: 2026-12-01
Estado: implementado; verificado y commiteado en `b4fbce8`

## Contexto

Cuando un worktree se borra a mano, el directorio desaparece pero git conserva
su inscripción administrativa. `delegate list` lo muestra `ausente`, `remove` no
puede actuar (`0099` sólo acepta un directorio vacío que todavía exista) y un
`apply` nuevo con el mismo slug de tarea choca con la inscripción vieja. Hoy la
única salida es `git worktree prune` a mano.

El problema es que `prune` es repo-wide: no recibe una ruta y descarta la
administración de todos los worktrees cuyo directorio falta, incluidos los que
Harpe no creó. Un comando que lo ejecutara sin mostrar el conjunto sería un
borrado a ciegas. El audit sí sabe qué rutas creó Harpe (`apply`/`launch`), así
que puede clasificar cada inscripción antes de pedir aprobación.

## Decisión

1. **`harpe delegate prune [--approve] [--include-unknown] [--text]`**, con
   `--repo`/`--dir` como el resto. Lee `git worktree list --porcelain`, se queda
   con las entradas que traen `prunable` (directorio ausente o `.git` roto;
   nunca un worktree vivo) y arma un informe: ruta, motivo de git, si el audit la
   registra y si el directorio todavía existe.
2. **Dry-run por defecto:** sin `--approve` no se ejecuta git; se imprime el
   informe (JSON `harpe-delegate-prune/v1`, o bloque con `--text`) con
   `prunable`, `audited`, `unknown` y las entradas. Es de sólo lectura; no
   escribe audit ni toca el repo.
3. **`--approve` con guardia de desconocidas:** si hay entradas que el audit no
   registra, el comando falla y no poda:
   `N inscripciones no auditadas; revisa el dry-run y usa --include-unknown si es deliberado`.
   Con `--include-unknown` se acepta el conjunto completo. La poda ejecuta
   `git worktree prune` (repo-wide) y vuelve a listar para informar `remaining`.
4. **Nunca toca un worktree vivo:** los que tienen directorio y `.git` no
   aparecen como `prunable`; el comando no los lista ni los poda.
5. **No se audita la poda:** es mantenimiento de git, no el retiro de una
   delegación; no agrega `remove` ni cambia `list`/`value`/`trace`. La delegación
   sigue `ausente`; lo que se recupera es la posibilidad de un `apply` nuevo al
   mismo slug. El veredicto sigue registrable porque el audit conserva
   `apply`/`launch`.
6. **Un residuo con directorio todavía existente** (`.git` borrado): el informe
   lo marca `existe: true` y el texto recomienda `delegate remove` para el
   directorio; la poda limpia sólo la administración.
7. **Sin daemon, protocolo ni mux:** es un comando de CLI; el inventario de
   `0098`/`0102` no cambia. Sin modelo, hooks, configuración global ni
   dependencias nuevas.

## Alcance explícito

- No se poda una inscripción desconocida sin `--include-unknown`; el default
  protege worktrees manuales.
- No se agrega una poda por ruta ni se finge: `git worktree prune` es repo-wide y
  el informe muestra el conjunto completo.
- No se ejecuta `prune` desde `remove` ni desde el inventario; la acción es
  explícita y con dry-run.
- No se borra ningún directorio: sólo la administración de git; un residuo vacío
  se retira con `remove` (`0099`).
- No se toca el audit, `delegate list`, `value` ni `trace`; no se marca la
  delegación como retirada.
- No se persiste nada ni se agrega configuración.
- Sin daemon, protocolo, modelo, hooks ni configuración global.

## Tests

- `crates/harpe-delegate/tests/delegate.rs` pasa de 22 a 24:
  1. `prune_dry_run_lists_an_audited_missing_worktree_without_touching_it`:
     repo real, `apply` y un worktree vivo adicional; borrar el directorio del
     aplicado; dry-run → `prunable: 1`, `audited: 1`, `unknown: 0`,
     `existe: false`; `git worktree list` y el audit no cambian; el vivo no
     aparece.
  2. `prune_approve_refuses_unknown_and_include_unknown_prunes_all`: `apply` más
     un `git worktree add` manual no auditado, borrar ambos directorios;
     `prune(true, false)` → error y nada se poda; `prune(true, true)` → `Ok`,
     `remaining: 0`, sólo queda el principal y el worktree vivo al lado intacto.
- `crates/harpe-tui/tests/delegate_prune.rs` NUEVO, 2 contratos: ayuda
  (`delegate --help` nombra `prune`; `prune --help` nombra `--approve`,
  `--include-unknown` y `--text`) y flujo en repo aislado (dry-run con `schema`,
  `prunable: 1`, `approved: false`, git sin tocar; `--approve` poda, queda sólo
  el principal y el audit no gana líneas). Target nuevo: `OK targets: 110`.
- `delegate_list` 3, `picker_filter` 56, `delegated_panel` 5, `value` 7,
  `list` 5, `keys_cli` 3 y `help_overlay` 6 sin cambios.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all` en verde: `OK targets: 110`,
  `Failed targets: 0`.

## Verificación (Windows, 2026-12-01)

- `apply` y borrar su directorio → `git worktree list --porcelain` con
  `prunable gitdir file points to non-existent location`; `delegate list`
  `ausente`.
- Dry-run:
  `{"schema":"harpe-delegate-prune/v1","approved":false,"include_unknown":false,"prunable":1,"audited":1,"unknown":0,"remaining":1,"entries":[{"worktree":"…\\repo-harpe-a","reason":"gitdir file points to non-existent location","audited":true,"exists":false}],"text":"…"}`;
  `--text` con cabecera, resumen, entrada `existe: no · auditada: sí` y
  `dry-run: no se ejecutó git; usa --approve para podar.`; `git worktree list` y
  el audit intactos.
- `--approve` → `remaining: 0`, `podado: quedan 0 prunables`;
  `git worktree list` sólo el principal; `delegate list` sigue `ausente`;
  `trace` sin `cerrar` nuevo; `apply` al mismo slug vuelve a funcionar.
- Worktree manual no auditado: dry-run `unknown: 1`; `--approve` →
  `Error: 1 inscripciones no auditadas; revisa el dry-run y usa --include-unknown si es deliberado`
  (exit 1) y no toca nada; `--include-unknown` poda la fantasma y el worktree
  vivo sigue en `git worktree list` y en disco.
- Worktree con `.git` borrado y directorio vacío: `existe: sí`, el texto
  recomienda `delegate remove`; `--approve` poda la administración y el
  directorio sigue; `remove --approve` lo borra después.
- Con un panel delegado vivo: dry-run `prunable: 0` /
  `Sin inscripciones prunables`; `--approve` no poda y el panel sigue `alive`.

## Consecuencias

- El caso del worktree ausente deja de necesitar `git worktree prune` a mano: un
  comando de Harpe lista el conjunto repo-wide, marca lo auditado y exige
  aprobación y `--include-unknown` para lo ajeno.
- La poda no reescribe el audit: la delegación queda `ausente` y el historial se
  conserva; sólo se recupera la posibilidad de reaplicar al mismo slug.
- Un worktree vivo no se toca; el riesgo queda en las inscripciones ya huérfanas
  y el dry-run lo muestra antes.
- El inventario sigue siendo de sólo lectura para este caso; una tecla `p` podría
  llamar al comando después, con la misma guardia.
- El dry-run y la poda son dos pasos: no hay `--include-unknown` implícito ni
  una poda automática dentro de `apply`/`remove`.
- La suite gana un target de CLI: 110.
