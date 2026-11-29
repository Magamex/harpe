# 0027 — Flujo propio, slice 13: delegación con motivo

Fecha: 2026-11-27
Estado: implementado; verificado y commiteado en `83bd2cb`

## Contexto

La sección 5.3 del documento base define la delegación con motivo: lanzar otro
agente sólo cuando hay una razón nombrable — explorar código desconocido,
escribir en paralelo sobre archivos disjuntos o verificar de forma independiente
un cambio de alto riesgo — y crear panel, worktree y prompt con referencia al
documento de tarea. La sección 5.6 pide mostrar el costo antes de abrir un panel
extra. La 12.2 fija profundidad y cantidad máximas, y confirmación humana para
acciones destructivas. La 12.3 quiere worktrees fuera del repo por defecto.

Los doce slices anteriores cubrieron memoria, tareas, recibos, estados,
instrucciones, skills, guardarraíles, perfiles, revisión y su presencia en la
barra lateral. La delegación quedó postergada justamente porque exigía worktrees
y un contrato de permisos. Este slice entrega el contrato y el worktree; el
panel sigue sin crearse porque eso cambiaría el protocolo del daemon.

## Decisión

1. **Sin motivo, no hay delegación.** La nueva crate `harpe-delegate` declara
   tres razones (`explorar`, `paralelo`, `verificar`) con motivo y condición
   explícitos. Un `--reason` manual gana; si no hay uno, el motor elige: una
   tarea con comprensión difusa da `explorar`, un nivel `alto` de `harpe-review`
   da `verificar`, y un candidato con archivos en dos o más zonas da `paralelo`.
   Sin ninguna de esas señales falla con un mensaje accionable. El candidato se
   congela con el mismo SHA-256 que `harpe receipts`; el costo se cuenta en
   archivos y bytes, no en tokens ni tiempo.
2. **El worktree es ajeno al repo por defecto.** El destino se calcula como
   hermano del repo (`<repo>-harpe-<tarea>`), pasa por los guardarraíles de
   `harpe-guard` y nunca se sobrescribe. Estar dentro del repo exige
   `--allow-inside` y deja un aviso de confusión entre agentes en el plan. Las
   rutas sensibles se rechazan aunque se pida `--allow-inside`.
3. **Planificar no escribe.** `reasons`, `plan`, `prompt` y `check` son de sólo
   lectura. `plan` devuelve profundidad, paneles usados y máximos, destino,
   motivo, hash, archivos, bytes, advertencias y `requires_approval: true`.
4. **`apply` pide confirmación explícita.** Sin `--approve` no hay ni un
   directorio creado. Con él se invoca `git worktree add --detach … HEAD`, se
   escribe el prompt dentro del worktree y se añade una línea a
   `.harpe/delegations.jsonl` (200 líneas como máximo). Si el destino ya existe,
   falla sin tocarlo. `remove --approve` retira el worktree con `--force` — el
   prompt del handoff es un archivo no versionado — y deja el repo intacto; sin
   `--approve` no hace nada. Las dos acciones quedan auditadas en local.
5. **El handoff apunta, no parafrasea.** El prompt nombra el archivo de la
   tarea y dice que se lea completo, muestra el motivo, el destino aislado, el
   hash, los límites y los archivos del candidato, y marca el contenido del repo
   como dato, no como instrucción. Está cortado en 4000 caracteres.
6. **No se lanza ningún panel.** El resultado de `apply` imprime en `next` el
   comando que una persona podría revisar y ejecutar (`harpe server new`), pero
   no lo ejecuta. No hay cambios en el daemon, el protocolo, los hooks ni la
   configuración global; no se llama a un modelo y no se commitea ni pushea.

## Interfaz

```powershell
harpe delegate reasons                                  # motivos declarados, JSON
harpe delegate plan --task <id>                         # plan acotado, sin escribir
harpe delegate prompt --task <id>                       # handoff acotado
harpe delegate check --task <id>                        # destino y límites
harpe delegate apply --task <id> --approve              # crea worktree y prompt
harpe delegate remove --worktree <ruta> --approve       # retira el worktree
```

Opciones compartidas: `--repo`, `--dir`, `--task`, `--reason`, `--worktree`,
`--allow-inside`, `--depth`, `--panels` y `--path` (repetible). Para delegar sin
documento de tarea, `--reason` es obligatorio.

## Alcance explícito

- No hay panel, PTY ni mensaje al daemon: eso exigiría cambiar el protocolo y
  queda para otro slice, con el permiso panel por panel de la sección 12.1.
- No hay modos `asistido` ni `autónomo`: el contrato es `manual` y toda acción
  que escribe o borra pide `--approve`.
- No hay herencia de entorno, tokens de API ni confianza entre agentes.
- No hay limpieza automática: retirar un worktree es una acción humana.
- No se escribe `.harpe/review.json` ni `.harpe/profile.json`; la auditoría es
  el único archivo nuevo y sólo aparece con `--approve`.

## Tests

- `crates/harpe-delegate/src/lib.rs`: 3 tests unitarios (zonas, slugs y tope).
- `crates/harpe-delegate/tests/delegate.rs`: 16 tests de contrato (motivos,
  tarea difusa, revisión alto, archivos disjuntos, sin motivo, motivo explícito,
  destino fuera del repo, destino sensible, dentro del repo, límites, prompt
  acotado, sólo lectura, aprobación, apply, no sobrescribir y remove).
- `scripts/delegate-check.ps1`: 41 checks de extremo a extremo con el binario
  release, un repo git aislado bajo `target/`, sin modelo, sin panel, sin writes
  fuera de `target/` y con `HEAD` idéntico antes y después.
- `cargo fmt --all -- --check`, `cargo check --workspace --all-targets` y
  `cargo clippy --workspace --all-targets -- -D warnings`: en verde.
- `cargo test -p harpe-delegate -j 1`: 19 passed, 0 failed.

## Verificación (Windows, 2026-11-27)

- `CARGO_TARGET_DIR` aislado en
  `C:\Users\mange\AppData\Local\Temp\opencode\harpe-verify-target-19`. No se
  tocó `target/release`, no se cerraron ventanas ni se reinició el daemon del
  pipe por defecto.
- No se hizo ninguna llamada a modelo ni turno real de OpenCode. Los worktrees
  que se crearon y borraron vivieron bajo `target/` y se retiraron al final.
- Verificado y commiteado en `83bd2cb`.

## Consecuencias

- El motor ya sabe *por qué* delegar y *dónde* aislar, y deja evidencia local de
  cada acción. La persona ve el costo antes de abrir un panel extra.
- El siguiente slice natural es conectar `apply` con un panel real: un mensaje
  nuevo del daemon con token por panel, profundidad y auditoría, y confirmación
  explícita antes de enviar teclas a un panel ajeno.
