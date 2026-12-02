# 0123 — Fan-out a varios agentes en un tab

Fecha: 2026-12-02
Estado: implementado; verificado y commiteado en `512e77b`

## Contexto

La delegación existente crea un único worktree y un único panel. Para comparar
enfoques hacía falta mandar el mismo candidato a dos o tres agentes y verlos
lado a lado, sin repetir el formulario ni congelar el candidato una vez por
hermano. El límite `MAX_PANELS` era 2, insuficiente para un fan de tres.

## Decisión

1. **Tres ranuras de comando en el formulario.** `DelegateForm` gana `command2`,
   `command3` y `command_slot`. `Tab` recorre comando 1 → 2 → 3 → motivo →
   tarea → rutas; `Shift+Tab` hace el camino inverso. El cursor, el recorte por
   cola y el preview usan la ranura activa. Las ranuras vacías se omiten.
2. **Una ranura = delegación simple; dos o tres = fan-out.** El mismo
   formulario sirve para ambos: si `form.commands()` devuelve más de un comando,
   la rama de planificación arma un lote; con uno solo se conserva el flujo de
   `0121`. La ranura 1 sigue siendo obligatoria.
3. **El límite de paneles sube a 3 en un solo lugar.** `MAX_PANELS` vive en
   `harpe-delegate` y `harpe-server` lo reexporta; `FAN_MAX = 3` acota el lote.
   El planificador y el daemon ya no pueden discrepar.
4. **Destinos hermanos y distintos.** `fan_targets` nombra los worktrees
   `<repo>-harpe-<task|hash8>-fan1..N`, siempre hermanos del repo y nunca el
   destino simple `<repo>-harpe-<task|hash8>`.
5. **Un candidato congelado para todo el grupo.** `candidate(repo, paths)` se
   llama una vez; cada plan usa ese hash. `fan_preflight` rechaza cualquier plan
   inseguro (destino existente) o con un candidato distinto antes de escribir
   nada.
6. **Primero todos los worktrees, después todos los paneles.** El lote se
   aplica completo antes de lanzar el primer `session.delegate`: un fallo
   posterior deja worktrees ya creados, pero nunca paneles huérfanos de un grupo
   a medio aplicar. `fan_partial(done, total, reason)` nombra el hermano que
   falló y cuántos quedaron.
7. **Un tab con nombre estable.** Los hermanos entran en un tab nuevo
   `fan-<hash8>`; `fan_tab_name` agrega `-2`, `-3`… si el nombre ya está tomado,
   y `Workspaces::add_named_tab` valida que el nombre sea libre, de hasta 24
   caracteres, y que haya al menos un id.
8. **Sólo un panel humano abre un fan.** `fan_allowed(delegated)` rechaza que un
   panel ya delegado inicie un fan-out encadenado.
9. **Ayudantes puros en `harpe-tui/src/fanout.rs`.** `slots` (usado por
   `DelegateForm::commands`), `fan_tab_name`, `fan_allowed`, `fan_partial` y
   `fan_preflight` no tocan git, PTY ni daemon. El modal de confirmación compone
   sus líneas con `FanInfo`: worktrees, hash corto, archivos y bytes totales y
   un renglón por comando con `handoff oculto`; nunca rutas, prompts ni tokens.
10. **Se reutiliza el protocolo.** Cada hermano viaja por `session.delegate` con
    `panels` igual a su índice 0-based; no hay RPC nuevo ni cambio de esquema.

## Alcance explícito

- Sin tecla nueva: `d` abre el mismo formulario del picker; `Tab` agrega ranuras.
- Sin comparación automática, merge ni veredicto: el operador compara en el tab.
- Sin cambios en el protocolo, hooks, modelo o configuración global; el daemon
  sólo reexporta `MAX_PANELS`.
- Sin entrada al CHANGELOG de `0.1.0` (el primer encabezado no cambia).
- El fan no reintenta ni borra los worktrees ya creados si un `apply` posterior
  falla; el aviso dice cuántos quedaron.
- El nombre `fan-<hash8>` se exige libre al planificar; el sufijo de
  `fan_tab_name` cubre una colisión que aparezca entre la confirmación y el
  `apply`.

## Tests

- `crates/harpe-tui/tests/fanout.rs` NUEVO, 5 contratos: ranuras con huecos y
  primera obligatoria; nombre de tab único y acotado; padre humano; fallo
  parcial nombra al hermano; preflight rechaza planes inseguros o candidatos
  mezclados antes de escribir.
- `crates/harpe-delegate/tests/delegate.rs`: nuevo
  `fan_targets_are_distinct_siblings_named_by_task_or_hash`; el límite de
  paneles acepta el tercero y rechaza el cuarto; total 25.
- `crates/harpe-tui/tests/tab_management.rs`: nuevo
  `add_named_tab_rejects_duplicates_long_names_and_empty_groups`; total 20.
- `crates/harpe-tui/tests/delegated_panel.rs`: el tercer panel delegado se
  acepta y el cuarto se rechaza; 5/5.
- `crates/harpe-tui/tests/picker_filter.rs`: el formulario recorre tres ranuras
  (los Tab de los contratos pasan de 3 a 5); 61/61.
- `cargo test --workspace` completo en verde; `fmt`, `clippy -D warnings` y
  `build --release` sin errores.
- `target\verify-all.ps1` → `OK targets: 114`, `Failed targets: 0`.

## Verificación (Windows, 2026-12-02)

- `cargo test -p harpe-delegate --test delegate` → 25/25.
- `cargo test -p harpe-tui --test fanout` → 5/5.
- `cargo test -p harpe-tui --test delegated_panel` → 5/5, incluido el tercer
  panel aceptado y el cuarto rechazado por el daemon.
- `cargo test -p harpe-tui --test tab_management --test tabs --test
  picker_filter` → 20/20, 20/20 y 61/61.
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D
  warnings` y `cargo build --release` en verde; `verify-all` 114/114.
- PTY real con `opencode.cmd`: fan de 2 → tab `fan-dd9b80db` con 2 paneles,
  worktrees hermanos; `b` desde el inventario retiró sólo `-fan2` y `fan1` quedó.
- Fan de 3: confirmación `fan: 3 worktrees · hash dd9b80db · 3 archivos · 84 B`;
  el audit tiene 3 `apply` y 3 `launch` con `panels` 1, 2, 3 (`depth` 1, que es
  `next_depth`); `delegate value` cuenta 3 paneles.
- Destino ocupado: con `-fan2` creado a mano, el fan falla antes de crear nada con
  `fan: el worktree … ya existe; no se creó ninguno` y `-fan1` no existe.
- `D` desde un panel delegado: no abre el formulario; avisa
  `el fan-out sale de un panel humano` y deja el picker como estaba.
- N=1: confirmación clásica (sin línea `fan:`), worktree sin `-fanN` y panel en un
  tab normal; regresión intacta.
- El rechazo por “ya hay un tab `fan-<hash8>`” está cubierto por el helper, pero
  no se ejercitó en PTY: con los worktrees ya creados el preflight corta antes.
  Queda como límite de la verificación manual, no como comportamiento afirmado.

## Consecuencias

- Un fan de tres crea tres worktrees y tres paneles en un tab nuevo, con un solo
  candidato congelado y una sola confirmación.
- Si `apply` falla en el segundo hermano, el primero queda en disco y el aviso
  dice `1 de 3 worktrees`; no se lanza ningún panel.
- `MAX_PANELS = 3` también permite una cadena de delegación de tres paneles.
- El tab del fan es estable por hash de candidato y el operador lo compara como
  cualquier otro tab: foco, layout y cierre no cambian.
- Repetir el mismo fan con el mismo candidato se rechaza antes de duplicar: por el
  tab `fan-<hash8>` abierto o por el preflight de los worktrees existentes, según
  cuál llegue primero; nunca crea un segundo tab en silencio.
