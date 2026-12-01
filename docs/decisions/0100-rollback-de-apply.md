# 0100 — Rollback de `apply`

Fecha: 2026-12-01
Estado: implementado; verificado y commiteado en `f8c962a`

## Contexto

`apply` hace, en orden: `git worktree add`, copiar el candidato, escribir el
prompt y auditar la línea `apply`. Si cualquiera de los tres últimos falla, el
worktree ya existe con su `.git` pero no hay línea en el audit: `delegate list`
no puede mostrarlo, `value` no lo cuenta y el operador sólo tiene el error.
`0099` permite retirarlo con `delegate remove` porque el camino con `.git` no
exige audit, pero hay que conocer la ruta y acordarse. `0086` documentó el caso
análogo del panel que no se lanza: allí el worktree está auditado y `list`/`b` lo
ven; acá no.

El audit es el registro de una delegación completa: escribirlo antes de copiar o
de escribir el prompt haría visible una delegación que no está lista.

## Decisión

1. **El audit sigue siendo el último paso.** No se registra nada antes de copiar
   ni de escribir el prompt; el orden `add → copy → prompt → audit` no cambia.
   Una línea `apply` sigue significando «worktree completo y prompt escrito».
2. **Un solo rollback para los tres pasos.** Se agrupan en un bloque que
   devuelve `Result<Applied>`; si falla cualquiera (copiar, prompt o auditar), se
   ejecuta `git worktree remove --force` sobre el worktree recién creado y se
   devuelve el error original. El camino feliz no agrega pasos.
3. **Sin auditoría en el rollback:** no deja línea `apply` ni `remove`; la
   delegación nunca existió y `list` no muestra el intento fallido.
4. **Si el rollback también falla**, el error conserva el original y agrega
   `; no se pudo deshacer el worktree <ruta>; bórralo a mano cuando ningún proceso lo esté usando`.
   El mensaje no sugiere `delegate remove` porque un residuo con contenido y sin
   audit no es aceptado por `0099`.
5. **Sólo se deshace lo que se creó:** si `git worktree add` falla, no se borra
   nada y se devuelve su error como hoy. No se toca el repo, el candidato
   original ni `.harpe`.
6. **El fallo del audit no se reintenta:** se deshace el worktree y el operador
   corrige `.harpe` y repite. Sin `--resume` ni audit parcial.
7. **Sin cambios en el resto:** no se tocan `remove`, `list`, `value`, `trace`
   ni el daemon; sin comando, tecla, protocolo, hooks, configuración global ni
   modelo.

## Alcance explícito

- No se toca el orden del audit ni se escribe una línea antes de tiempo.
- No se deshace un worktree que ya existía antes de `apply` (el código lo
  rechaza antes de `git worktree add`).
- No se cubre un fallo de `git worktree add` que deje un directorio parcial; el
  `add` no creó un worktree completo.
- No se toca el caso del panel que no se lanza después de un `apply` exitoso
  (`0086`): ese worktree está auditado y se ve en `list`.
- No se agregan reintentos, `--resume` ni un audit parcial.
- Sin daemon, protocolo, modelo, hooks ni configuración global.

## Tests

- `crates/harpe-delegate/tests/delegate.rs` pasa de 21 a 22 con
  `apply_rolls_back_when_the_audit_cannot_be_written`: repo git real con `dir`
  apuntando a un ARCHIVO (no directorio); `plan` calcula el destino; `apply` crea
  el worktree, copia y escribe el prompt, y falla al auditar; se comprueba que el
  worktree ya no existe, que `git worktree list` no lo contiene y que el repo
  original quedó intacto.
- Los tests existentes de `apply` (creación, copia, destino existente,
  aprobación) no cambian; `remove` tampoco en el camino feliz.
- `value` 7, `list` 5, `delegated_panel` 5, `picker_filter` 54, `keys_cli` 3 y
  `help_overlay` 6 sin cambios. Sin archivos nuevos: `OK targets: 109`.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all` en verde.

## Verificación (Windows, 2026-12-01)

- `.harpe` como ARCHIVO y un cambio sin commit: `plan` correcto;
  `apply --approve` → `Error: create .harpe` / `os error 183`; el worktree no
  existe, `git worktree list` sólo muestra el repo, `git status` conserva el
  cambio original y no hay audit.
- Borrado el archivo `.harpe`: `apply` crea worktree, prompt y línea `apply`;
  `list` lo muestra `aplicada`.
- Mux con `.harpe` archivo: `D` y `y` → aviso de error y ningún worktree nuevo;
  corregido, `D` y `y` crean el panel y el worktree.
- Rollback forzado a fallar (watcher bloqueando `README.md` durante la copia):
  `Error: copiar el candidato al worktree; no se pudo deshacer el worktree <ruta>; bórralo a mano cuando ningún proceso lo esté usando`;
  el directorio queda con `README.md`, sin `.git` y sin audit; el mensaje no
  menciona `delegate remove`.
- Destino ya existente: `apply` falla antes del `git worktree add` y el worktree
  previo queda intacto.

## Consecuencias

- Un fallo de copia, prompt o audit ya no deja un worktree huérfano invisible: se
  deshace y el audit sigue siendo la única fuente de delegaciones completas.
- El camino feliz conserva el orden y los mismos pasos; el costo es un `match`
  y, en el error, un `git worktree remove`.
- Un fallo del audit deshace un worktree preparado; es preferible a una
  delegación fantasma, y el operador reintenta tras corregir `.harpe`.
- Si el rollback falla, el residuo con contenido se borra a mano: `0099` no lo
  acepta (no es vacío ni auditado). Queda como límite explícito.
- El caso del panel no lanzado (`0086`) sigue siendo un worktree auditado y
  visible.
- Un `add` fallido a medias sigue fuera de alcance; el soak del flujo completo
  queda como candidato siguiente.
