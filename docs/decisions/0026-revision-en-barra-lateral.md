# 0026 — Flujo propio, slice 12: revisión visible en la barra lateral

Fecha: 2026-11-27
Estado: implementado; verificado y commiteado en `4ac2700`

## Contexto

El slice 11 (`docs/decisions/0025`) entregó un motor determinista de revisión
por niveles, pero sólo consultable por CLI: `harpe review classify`, `plan` y
`prompt`. La sección 5.5 del documento base postergó dos piezas: mostrar la
revisión en la barra lateral y delegar con motivo. Éste toma la primera y deja
la delegación pendiente porque sigue exigiendo worktrees y un contrato de
permisos que todavía no existen.

Los slices anteriores ya pusieron estados derivados, perfiles y guardarraíles en
`harpe agents`. La revisión debía aparecer con el mismo patrón: derivada de
archivos, filtrada por perfil, acotada y sin tocar el daemon.

## Decisión

1. **La barra lateral muestra un estado derivado, no un informe.** La nueva
   constante `REVIEW_REFRESH` (5 s) evita ejecutar `git diff` en cada sondeo del
   dashboard (250 ms por defecto).
   `harpe_tui::review::observe` congela el mismo candidato que `harpe receipts`
   (`candidate_paths`) y delega el nivel, las señales, las lentes y el hash en
   `harpe-review`. El detalle muestra `revisión: <nivel> · N lentes · M señales
   [· independiente] · <8 chars del hash>`; la fila muestra `rev:<nivel>` sólo
   cuando hay un candidato listo. El hash completo nunca se imprime en la TUI.
2. **Los errores son datos, no excepciones de la UI.** Un `review.json` con
   schema ajeno, reglas duplicadas o patrones inválidos produce
   `ReviewStatus::Error` con un mensaje de una línea y 160 caracteres como
   máximo. Un repo sin candidatos produce `sin candidatos`. Ninguno de los dos
   oculta el estado del PTY ni detiene el dashboard.
3. **El perfil decide quién lo ve.** `FlowPlan` gana el campo booleano
   `review_required` y `pieces()` gana la fila `review`. `minimo` y `off` lo
   apagan; `equilibrado` y `riguroso` lo encienden. Un panel en `off` ve
   `revisión: off` aunque el repo tenga un candidato `alto`. La notificación por
   flanco sigue dependiendo sólo del bloqueo del agente o de una decisión
   pendiente: la revisión **nunca dispara un aviso** y no cambia el estado de
   `harpe workflow`.
4. **El daemon queda intacto.** La observación se hace en el cliente: `harpe
   agents` acepta `--repo` (por defecto `.`), `harpe workflow state` también y
   añade la clave `review` a su JSON. No hay mensajes nuevos en el pipe, ni
   hooks, ni escritura de configuración global. Si el archivo de perfil no se
   puede leer, se muestra el error en el detalle del panel y la revisión se
   calcula igual; el estado del PTY manda.
5. **La información es local y barata.** No se llama a un modelo, no se corre
   ningún check y no se envía nada a otro agente. `harpe review prompt` sigue
   siendo la única forma de obtener texto para un revisor; la persona elige
   modelo y decide si lo usa.

## Interfaz

```powershell
harpe agents --workflow-dir .harpe --repo .
harpe workflow state                         # ahora incluye "review"
harpe workflow state --dir otra/raiz --repo otro/repo
harpe workflow state --panel abc123          # aplica el perfil del panel
harpe profile show                           # "review" aparece en pieces
```

`harpe agents` sigue sin requerir un repo: si no hay candidatos muestra `sin
candidatos` y sigue mostrando sesiones y recursos igual que antes.

## Alcance explícito

- No hay delegación, worktrees ni prompts enviados en este slice; se cubrieron
  después en `0027`/`0028`.
- No hay notificación nueva, ni cambio en las transiciones de `harpe-workflow`.
- No hay caché persistente ni índice: cada observación se recalcula en memoria.
- No se escriben `.harpe/review.json` ni `.harpe/profile.json` por defecto.
- No hay cambios en el daemon, el protocolo, los hooks ni la configuración
  global.

## Tests

- `crates/harpe-tui/tests/review_observe.rs`: 7 tests de contrato (sin
  candidatos, candidato aburrido, auth + concurrencia, panel `off`, reglas
  rotas, sólo lectura y JSON estable).
- `crates/harpe-tui/tests/agents_dashboard.rs`: 2 tests nuevos (nivel visible en
  fila y detalle; `off` oculta la revisión pero no el permiso pendiente). Los
  contratos anteriores de notificación por flanco siguen pasando.
- `crates/harpe-profile/tests/profile.rs`: 1 test nuevo (`review` es una pieza
  declarada y los perfiles la pueden apagar).
- `crates/harpe-review` sigue con 17 tests de contrato; se reutiliza tal cual.
- `scripts/review-sidebar-check.ps1`: 19 checks de extremo a extremo con el
  binario release, un repo git aislado bajo `target/`, sin modelo, sin writes
  fuera de `target/` y con `HEAD` idéntico antes y después.
- `cargo fmt --all -- --check`: limpio.
- `cargo check --workspace --all-targets`: exit 0.
- `cargo test -p harpe-profile -p harpe-tui -j 1`: en verde.

## Verificación (Windows, 2026-11-27)

- `CARGO_TARGET_DIR` aislado en
  `C:\Users\mange\AppData\Local\Temp\opencode\harpe-verify-target-19`. No se
  tocó `target/release`, no se cerraron ventanas ni se reinició el daemon del
  pipe por defecto.
- No se hizo ninguna llamada a modelo ni turno real de OpenCode; la vista se
  comprobó con `TestBackend` y con `harpe workflow state`, no con una sesión
  interactiva.
- Verificado y commiteado en `4ac2700`.

## Consecuencias

- El nivel de revisión pasa de ser un dato que se consulta a un dato que se ve
  mientras se supervisa a los agentes, sin volverse una notificación más.
- El siguiente slice natural es la delegación con motivo: abrir un worktree por
  hallazgo, fijar un límite de profundidad y pedir permiso explícito antes de
  escribir o ejecutar algo fuera de él.
