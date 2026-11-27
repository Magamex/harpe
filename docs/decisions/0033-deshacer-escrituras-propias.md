# 0033 — Flujo propio, slice 19: deshacer escrituras propias

Fecha: 2026-11-27
Estado: implementado; pendiente de revisión humana

## Contexto

`0021` introdujo un backup preservado antes de sobrescribir configuración y
`0020`/`0022` lo usan al instalar instrucciones y skills. Hasta ahora ese backup
sólo servía para inspeccionarlo a mano: Harpe sabía conservar la versión
original, pero no ofrecía una forma declarada de volver a ella. Si una
instalación dejaba un archivo mal escrito, la persona tenía que copiar el
`.harpe-backup` con sus manos y recordar qué ruta era segura. Este slice cierra
ese circuito con un deshacer acotado, sin convertirlo en un sistema de control
de versiones.

## Decisión

1. **Dos fases, una sola bandera.** Sin `--approve`, `harpe guard undo` imprime
   un JSON de diagnóstico y no escribe nada. Con `--approve`, restaura los bytes
   del backup y reporta `restored: true`. No hay modo implícito de escritura.
2. **El backup se conserva siempre.** La restauración es atómica (archivo
   temporal junto al destino y `rename`), pero nunca elimina ni reemplaza el
   `.harpe-backup`. Varios deshaceres seguidos siguen trayendo la versión más
   antigua, que es justamente la que se quiso preservar.
3. **Las mismas reglas que cualquier escritura.** El destino pasa por
   `require_safe`: las rutas sensibles se rechazan aunque se pase
   `--allow-outside`, y una ruta fuera del repo exige esa confirmación
   explícita. El backup tampoco se inventa: si no existe, falla con un mensaje
   accionable en vez de copiar los bytes actuales sobre él.
4. **El informe no filtra contenido.** Incluye ruta, backup, motivo, tamaño y
   SHA-256 de los bytes que se restaurarían. Nunca incluye el cuerpo del
   archivo, así que un error o un log no reproduce secretos.
5. **Sirve también para archivos borrados.** Si el destino no existe pero su
   backup sí, la restauración lo recrea. No hay distinción entre «volver atrás»
   y «recuperar»: ambas son la misma operación sobre el backup preservado.
6. **Sin cambios de alcance.** No hay daemon, protocolo, hooks, configuración
   global, commit ni llamada a modelo. Este comando no decide qué escribir:
   sólo deshace una escritura que Harpe ya había auditado con un backup.

## Interfaz

```powershell
harpe guard --repo . undo --file AGENTS.md                 # diagnóstico, sin escribir
harpe guard --repo . undo --file AGENTS.md --approve       # restaura desde el backup
harpe guard --repo . undo --file ../x.md --allow-outside --approve
```

Salida acotada:

```json
{
  "schema": "harpe-guard-undo/v1",
  "path": "AGENTS.md",
  "backup": "AGENTS.md.harpe-backup",
  "allowed": true,
  "reason": null,
  "target_exists": true,
  "backup_exists": true,
  "bytes": 42,
  "sha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
  "approved": true,
  "restored": true
}
```

## Alcance explícito

- No es un historial: hay un solo backup por archivo y se conserva el más
  antiguo. Para versiones intermedias, la persona usa git o sus propios
  archivos.
- El hash autentica los bytes del backup, no la identidad de quien escribió.
  No sustituye a la revisión humana.
- Restaurar no borra ni reescribe el `.harpe-backup`; por eso el comando es
  repetible y seguro ante un segundo arrepentimiento.
- `--allow-outside` nunca relaja la lista de rutas sensibles; sólo el límite
  del repositorio.

## Tests

- `crates/harpe-guard/tests/undo.rs`: 8 tests (dry run, restauración con
  backup preservado, backup ausente, segundo deshacer, ruta sensible, ruta
  externa, archivo borrado e informe sin contenido).
- `crates/harpe-tui/tests/guard_undo.rs`: 6 tests de CLI (ayuda, dry run,
  aprobación, secreto no repetido, ruta sensible y confirmación de externo).
- `scripts/guard-undo-check.ps1`: 23 checks de extremo a extremo que además
  comprueban que el `AGENTS.md` real y el HEAD del repo quedan intactos.

## Verificación (Windows, 2026-11-27)

- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
  -D warnings`, `cargo test --workspace -j 1` y `cargo build --release`: en
  verde, con `CARGO_TARGET_DIR` aislado.
- `scripts/guard-undo-check.ps1`: 23 checks en verde.
- Regresiones verdes: `guard-check.ps1`, `instructions-check.ps1`,
  `skills-check.ps1`, `sidebar-step-check.ps1`. `git diff --check`: sin errores.
  No se hizo ninguna llamada a modelo ni se tocó un archivo del repo real.

## Consecuencias

- El backup que `0021` ya creaba ahora tiene un camino de vuelta declarado y
  con aprobación explícita, sin ampliar el alcance del guardarraíl.
- El siguiente paso es la revisión humana de este slice y, si se aprueba, el
  commit local.
