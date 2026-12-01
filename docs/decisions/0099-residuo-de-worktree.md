# 0099 — Residuo de un worktree a medias

Fecha: 2026-12-01
Estado: implementado; verificado y commiteado en `4b32363`

## Contexto

`0096` documentó el límite: si `git worktree remove` falla a medias (por ejemplo,
un proceso con el cwd dentro), git ya borró `.git` y los archivos, pero el
directorio no se puede eliminar y queda vacío. `delegate list` lo muestra
`ausente`, pero `delegate remove --approve` lo rechaza con «no es un worktree
gestionado» porque exige `.git`, y `session.retire` ya cerró el panel. El
operador termina borrando el directorio a mano. El audit conserva la línea
`apply`/`launch` de esa ruta, así que Harpe puede distinguir su propio residuo de
un directorio vacío cualquiera.

## Decisión

1. **En `harpe_delegate::remove`, cuando el destino no tiene `.git`**, se acepta
   sólo si existe, `symlink_metadata` dice que es un directorio real (no un
   symlink), `read_dir` no encuentra ninguna entrada, no es el repo y
   `check_target` lo permite. Además, el audit debe tener una línea
   `apply`/`launch` con esa ruta, comparada por `path_key` sobre rutas absolutas
   resueltas con `absolute(repo, ...)`. Sin esa prueba se rechaza:
   `delegate remove` no borra directorios vacíos ajenos.
2. **Se borra con `remove_dir`, no con `remove_dir_all`:** si aparece una
   entrada entre la comprobación y el borrado, falla. Un directorio con
   archivos, con `.git`, un symlink o una ruta sensible se rechazan igual que
   hoy.
3. **El camino normal no cambia:** con `.git`, `git worktree remove --force` y
   auditoría `remove`, sin exigir el audit (comportamiento actual).
4. **Recuperación en la misma llamada:** si `git worktree remove --force` falla,
   antes de devolver el error se comprueba si el destino quedó como residuo
   válido (real, vacío, auditado y con guardarraíl). Si sí, se borra con
   `remove_dir` y se audita `remove`; la operación devuelve `Ok`. Si conserva
   contenido, se devuelve el error original y no se audita.
5. **El audit no cambia de formato:** la misma línea `remove` con
   `approved: true`, sin candidato; `list` sigue viendo la delegación `ausente`
   y `trace` conserva el cierre.
6. **El daemon se beneficia sin tocar el protocolo:** `session.retire` cierra el
   panel y llama a `remove`. Si el directorio todavía está en uso (el cwd del
   proceso recién cerrado), el primer intento falla con `closed:true` y el error;
   cuando el proceso termina, la CLI `delegate remove --approve` limpia el mismo
   residuo. Esta carrera es esperada, no un fallo de la pieza.
7. **Sin comando, tecla, prune ni protocolo nuevos;** no se toca `apply`.

## Alcance explícito

- Sólo se limpia un directorio **vacío y sin `.git`**; un directorio con
  contenido (aunque sea un archivo bloqueado) no se borra.
- No se limpia un worktree ausente (borrado a mano): su inscripción git queda
  para `git worktree prune`, como documenta `0088`.
- No se borra un directorio vacío que no esté en el audit, aunque se llame como
  un worktree de Harpe.
- No se usa `remove_dir_all`; no se sigue un symlink; no se toca el repo como
  destino.
- No se audita un fallo con contenido: el error se informa y el directorio se
  borra a mano.
- No se toca `apply`: un `apply` fallido después de `git worktree add` sigue
  dejando un worktree sin audit; su rollback sería otra decisión.
- Sin daemon, protocolo, modelo, hooks ni configuración global.

## Tests

- `crates/harpe-delegate/tests/delegate.rs` pasa de 19 a 21:
  1. `remove_cleans_an_audited_empty_residue`: `apply` real, borrar el
     directorio, recrearlo vacío y `remove(true)` → `Ok`; el directorio
     desaparece, el repo queda intacto y el audit gana `remove` con
     `approved: true`.
  2. `remove_refuses_an_empty_directory_without_an_audit_or_with_content`: un
     directorio registrado con un archivo → rechazo, intacto y sin auditar; un
     directorio vacío sin audit → rechazo y sigue existiendo.
- `value` 7, `list` 5, `delegated_panel` 5, `picker_filter` 54, `keys_cli` 3 y
  `help_overlay` 6 sin cambios. Sin archivos nuevos: `OK targets: 109`.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all` en verde.

## Verificación (Windows, 2026-12-01)

- `apply` → `list` `aplicada`; borrar el worktree y recrearlo vacío → `list`
  `ausente`; `delegate remove --worktree … --approve` → `Ok`, el directorio
  desaparece, `trace` conserva `aplicar`/`cerrar` y el audit gana `remove`.
- Residuo con contenido (`nota.txt`, sin `.git`) →
  `el worktree … no es un residuo vacío auditado; no se borra`; el archivo
  sigue y no se audita.
- Un directorio vacío hermano no auditado (`repo-harpe-otro`) → mismo rechazo y
  sigue existiendo.
- Fallo real con `cmd.exe` con cwd dentro: git falla y el fallback no puede
  borrar (`os error 32`), sin auditar; tras cerrar el proceso,
  `remove --approve` limpia el residuo vacío (`Ok` y `remove` en el audit).
- `server retire` sobre un panel cuyo worktree se vació a mano: el panel se
  cierra, pero el fallback choca con el proceso que se acaba de cerrar
  (`closed:true`, `os error 32`) y el directorio vacío queda hasta un
  `delegate remove` posterior, que sí lo limpia. Con contenido: `closed:true`
  con el error de residuo no auditado.
- Sensibles: el repo como destino → `no es un worktree gestionado`;
  `C:\Users\mange\.ssh` → `destino rechazado (claves SSH)`. Un symlink no se
  pudo crear sin privilegios; el código lo rechaza por `symlink_metadata`.

## Consecuencias

- El límite de `0096` deja de ser manual para el caso real: un directorio vacío
  sin `.git` se limpia desde Harpe, con la prueba del audit y sin borrado
  recursivo.
- `remove` no se convierte en un borrador genérico: sólo acepta un directorio
  real, vacío, no sensible y registrado.
- El primer `session.retire` puede recuperarse solo si el directorio ya quedó
  libre; si un proceso lo mantiene ocupado, devuelve `closed:true` con el error
  y la CLI limpia después.
- Un residuo con contenido (archivo bloqueado) sigue siendo manual: no se
  agrega `remove_dir_all` ni un `--force` que borre datos.
- Un worktree ausente con inscripción git sigue necesitando `git worktree prune`.
- Si `apply` falla después de `git worktree add`, su worktree sin audit sigue
  siendo otro caso; el rollback de `apply` sería la pieza siguiente.
