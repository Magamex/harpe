# 0090 — Candidato real en la CLI

Fecha: 2026-12-01
Estado: implementado; verificado y commiteado en `f083520`

## Contexto

`0087` hizo que el formulario del picker congelara el diff contra `HEAD` más los
archivos no rastreados, sin `.harpe/` ni `.harpe-delegation.md`. Pero esa regla
vivía en `harpe-tui::delegation`, que sólo usa el mux. La CLI armaba
`DelegateRequest.paths` directo desde `--path`; sin `--path` congelaba la lista
vacía (`0 archivos · 0 B`) y creaba un worktree con `HEAD` limpio. El README
documenta `harpe delegate apply --task <id> --approve`, así que el camino más
visible producía un worktree sin el trabajo que el operador creía delegar.
`0088` lo había registrado como desviación observada.

Alternativa descartada: selección manual de paths, que necesita UI y un contrato
de "vacío explícito"; queda como slice aparte.

## Decisión

1. **El filtro se muda al motor.** `harpe-delegate` expone `candidate_paths(repo)`
   e `is_candidate_path(path)`, la misma lista que armaba el picker (diff contra
   `HEAD` más no rastreados; descarta `.harpe/`, `.harpe-delegation.md` y rutas
   que ya no son archivo). `harpe-tui::delegation` reexporta y deja de duplicar.
2. **Sin `--path`, la CLI congela el candidato real.** `request_for` usa
   `candidate_paths(&repo)` cuando la lista del operador está vacía. Con `--path`
   explícito manda esa lista y no se amplía.
3. **`--no-candidate` conserva el comportamiento viejo de forma explícita.** Usa
   `conflicts_with = "paths"`; sin el flag no hay forma silenciosa de pedir
   `HEAD` limpio.
4. **Un repo limpio no es error:** lista vacía, plan exploratorio
   (`0 archivos · 0 B`) y `apply` sigue funcionando. Sin repo git,
   `candidate_paths` devuelve vacío.
5. **Las bajas no entran por defecto.** Se descartan las rutas que ya no son
   archivo; una desaparición deliberada se expresa con `--path`, que `0087` ya
   copia como borrado. Asimetría documentada, no corregida aquí.
6. **El modal no cambia.** Sigue congelando al abrir el formulario; sólo cambia
   de dónde sale el filtro. Sin teclas nuevas, sin selección manual, sin cambios
   en el resumen ni en el handoff.
7. **Sin tocar el resto.** Sin daemon, protocolo, hooks, configuración global,
   modelo ni dependencias nuevas.

## Alcance explícito

- No hay selección manual de paths: se elige con `--path` o se acepta el árbol
  completo.
- No cambia la lógica de freeze, copia, hash, límites ni aprobación; sólo se
  llena `paths` antes de construir el request.
- No se tocan `list`, `value`, `trace` ni `remove`.
- No se incluyen bajas ni renombrados detectados por git.
- Sin escritura fuera del worktree que `apply` ya crea.

## Tests

- `crates/harpe-delegate/tests/delegate.rs` pasa de 17 a 18 con
  `the_candidate_comes_from_the_real_working_tree`: README modificado y
  `src/nuevo.txt` no rastreado, con `.harpe/` y `.harpe-delegation.md`
  presentes, devuelve exactamente esos dos en orden; `plan` con esa lista da
  2 archivos, bytes mayores que cero y el mismo hash que pasando los paths a
  mano; un repo limpio devuelve vacío.
- `crates/harpe-tui/tests/delegate_defaults.rs` NUEVO, 2 contratos: `plan` y
  `apply --help` muestran `--no-candidate`, y `--path` con `--no-candidate`
  falla por conflicto de clap; en un repo aislado, `plan` sin `--path` da
  `files: 2` y `bytes > 0`, con `--no-candidate` da 0 y `.harpe/` nunca aparece.
- `delegation_handoff.rs` sigue en 4; `list` 5/5 y `value` 7/7 sin regresión.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all` en verde: `OK targets: 109`,
  `Failed targets: 0`.

## Verificación (Windows, 2026-12-01)

- Repo aislado con `README.md` modificado, `src/nuevo.txt` no rastreado,
  `.harpe/delegations.jsonl` y `.harpe-delegation.md` escritos a mano.
- `plan --reason explorar` → `files: 2`, `bytes: 41`, `candidate: d0ccf104…`
  (distinto del vacío `e3b0c442…`), prompt con 2 archivos y sólo `- README.md`
  y `- src/nuevo.txt`; sin `.harpe` en la salida y sin escribir nada.
- `plan --path README.md` → `files: 1`, `bytes: 28`; `--no-candidate` →
  `files: 0`, `bytes: 0`, hash vacío; `--path` con `--no-candidate` → exit 2
  con el error de clap y `.harpe` intacto.
- `apply --approve` → el worktree trae el README modificado y `src/nuevo.txt`,
  sin `.harpe/`; su `.harpe-delegation.md` es el handoff generado por Harpe, no
  un candidato copiado. `list --text` → `d0ccf104 · explorar · 2 archivos,
  41 bytes`.
- PTY real (118x37): `D` sobre una fila muestra `candidato: d0ccf104 · 2 archivos
  · 41 B`, idéntico al CLI; `v` abre `Delegar · handoff` con pie `1/17`;
  `n`/`Esc` no escriben y no crean worktree.
- Repo limpio → `plan` da `files: 0` sin error. `delegate plan --help` y
  `apply --help` muestran `--no-candidate`; `delegate --help` sólo lista
  subcomandos, porque la bandera se aplana en las opciones de cada uno y no en
  el padre.

## Consecuencias

- La CLI y el picker congelan el mismo candidato; el ejemplo del README deja de
  producir worktrees vacíos.
- `--no-candidate` hace explícito el caso exploratorio que antes era el default
  silencioso.
- Un repo limpio sigue siendo exploratorio y no hay error nuevo.
- Bajas y renombrados no viajan en el candidato por defecto; `--path` sigue
  siendo la puerta.
- La selección manual de paths queda como slice aparte; este cambio unifica el
  default y añade el "vacío explícito" que aquella pieza necesitará.
- Si `candidate_paths` crece (filtros por extensión o tamaño), picker y CLI se
  mueven juntos por construcción.
