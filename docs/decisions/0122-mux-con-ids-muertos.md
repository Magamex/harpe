# 0122 — Un id muerto no tumbe el mux

Fecha: 2026-12-02
Estado: implementado; verificado y commiteado en `f305fb8`

## Contexto

`harpe mux <id>` con una sesión ya terminada terminaba en pánico. La causa no era
`tab()` sino la guarda: `if tree.active_ids().is_empty()` llamaba a
`active_ids()`, que pasa por `tab()` e indexa `workspaces[active]` y
`tabs[active]` con listas vacías. `prune_empty` deja el árbol vacío a propósito
(no queda nada adjuntable) y la guarda usaba justo la función que asumía que la
guarda ya había pasado.

El mismo agujero existía en marcha, sin ids mal pasados: cerrar o retirar el
último panel deja el árbol vacío y la rama llamaba a `reattach_active`, que
empieza con `tab()`.

## Decisión

1. **El árbol vacío es un estado, no un error de índice.** `Workspaces` gana
   `is_empty()`; `active_ids()` usa `get()` y devuelve `Vec::new()` sin indexar
   si no hay tab; `tab()` y `tab_mut()` conservan su firma y llevan
   `debug_assert!(!workspaces.is_empty())`.
2. **La guarda de entrada es `tree.is_empty()`**, no `active_ids()`, con mensaje
   según el motivo.
3. **La validación y la poda suben antes de**
   `install_panic_restore()`/`enter_dashboard_terminal()`: un id muerto es un
   error de CLI (exit 1, stderr), sin parpadeo de pantalla alternativa.
4. **En marcha, `reattach_active` devuelve `Ok(())`** sin adjuntar con árbol
   vacío; las ramas que podan (`retain_sessions`, cierre por picker, retiro
   `b`/`x`) comprueban el vacío antes de reattach y, si no queda nada, avisan
   `no queda ningún panel; saliendo` y salen con error; hay una red de seguridad
   al inicio del loop.
5. **`empty_tree_reason(requested, infos, tokens, restored) -> String`**, pura:
   `restored` → layout; delegados vivos sin token → `--token ID=TOKEN`; pedidos
   no vivos →
   `ninguna de las sesiones pedidas está viva: <3 ids cortos> · crea una con scripts\new.ps1`;
   mezcla → motivo dominante más `N omitidas`; tope de 160 caracteres.
6. **Aviso de poda al adjuntar:** `prune_unattachable` devuelve
   `Pruned { dead, untokened }` y `prune_notice` distingue
   `N paneles ya no vivos: omitidos`,
   `N paneles delegados sin token: omitidos` o
   `N paneles omitidos (M ya no vivos, K sin token)`.
7. **Precedencia de `0080` respetada:** si una sesión muere por fuera y quitarla
   dejaría el árbol vacío, `retain_sessions` conserva el layout y el mux NO sale;
   sólo sale cuando una acción del usuario (cierre o retiro) quita el último
   panel. Un id que el daemon ya no lista sigue fallando con el error de attach
   (asimetría aceptada).

## Alcance explícito

- No se toca el daemon ni el protocolo.
- No se toca `resolve_ids` ni `from_specs`.
- No hay estado vacío navegable: sin paneles, se sale con mensaje.
- No se cambian otros mensajes (`queda un tab`, `sin sesiones`) más allá de
  reusar la pista de `scripts\new.ps1`.
- Sin dependencia ni test de terminal nuevo.
- Sin entrada al CHANGELOG de `0.1.0` (el primer encabezado no cambia; si se abre
  `0.1.1`, este fix va ahí).
- Sin modelo, hooks ni configuración global.

## Tests

- `crates/harpe-tui/tests/tabs.rs` pasa de 18 a 20:
  1. `pruning_every_session_leaves_an_empty_tree`: `from_specs` más
     `remove_session` y `prune_empty` dejan `is_empty()`, `workspaces.len()==0`
     y `active==0`.
  2. `an_empty_tree_reports_no_active_ids_without_panicking`: sobre el árbol
     vacío, `active_ids()` devuelve `[]`.
- `crates/harpe-tui/tests/mux_empty.rs` NUEVO, 4 contratos: id muerto más pista;
  delegado sin token con `N omitidas` en la mezcla; `restored`; 5 ids reducidos
  a 3 cortos más `…`, con tope de 160.
- La lib de `harpe-tui` pasa de 47 a 48 con
  `dead_and_untokened_panels_are_counted_and_named_separately` (vivo, muerto,
  delegado sin token y con token → `Pruned { dead: 1, untokened: 1 }`, mensaje
  combinado).
- `OK targets: 113`, `Failed: 0`; `fmt`, `clippy -D warnings` y
  `build --release` en verde.

## Verificación (Windows, 2026-12-02)

- `mux <id-muerto>` →
  `Error: ninguna de las sesiones pedidas está viva: c6356e60 · crea una con scripts\new.ps1`,
  exit 1, sin pánico ni pantalla alternativa (el release previo paniqueaba en
  `workspaces.rs:122`).
- `mux <vivo>,<muerto>` → abre el vivo y avisa `1 paneles ya no vivos: omitidos`.
- `mux <vivo>,<delegado-sin-token>` →
  `1 paneles delegados sin token: omitidos`; con mezcla →
  `2 paneles omitidos (1 ya no vivos, 1 sin token)`.
- Acción que deja el árbol vacío: mux con un panel delegado y su `--token`;
  `b` y `y` retiran (sesión fuera, worktree borrado) →
  `Error: no queda ningún panel; saliendo`, terminal restaurada, exit 1, sin
  pánico.
- Muerte externa: `server close <id>` con un solo panel → NO sale, conserva el
  panel muerto (`de542c91 . … 0 B`), `r` avisa lo de siempre y no hay pánico
  (`0080`).
- `--restore-layout` sin vivas → `el layout guardado no tiene sesiones vivas`,
  exit 1.
- `mux <delegado-sin-token>` → `--token ID=TOKEN`, exit 1.
- 5 ids muertos → nombra 3 y termina en `…` (116 caracteres), exit 1.
- Caso normal con dos vivas: paneles 71x57 y 70x57; `Ctrl+B q` sale con 0.

## Consecuencias

- Un id muerto produce un error de una línea con exit 1 antes de tocar la
  pantalla.
- El mux no puede paniquear por un árbol vacío, venga de la CLI, un refresco o
  una acción; el vacío se comprueba donde se produce.
- `tab()` conserva firma y sus 52 llamadas; el invariante queda con `debug_assert`
  y dos guardas reales.
- Salir cuando una acción quita el último panel es deliberado; la muerte externa
  conserva el layout según `0080`.
- Queda la asimetría aceptada de un id que el daemon ya no lista (error de
  attach, no el mensaje nuevo).
