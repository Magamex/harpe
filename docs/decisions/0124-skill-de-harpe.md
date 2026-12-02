# 0124 — Skill de Harpe para agentes

Fecha: 2026-12-02
Estado: implementado; verificado y commiteado en `e5fb6d2`

## Contexto

Harpe ya tenía una biblioteca de skills por contexto y una convención verificada
para OpenCode (`.opencode/skills/<id>/SKILL.md`), pero ningún agente sabía cómo
orquestar Harpe: listar sesiones, crear o cerrar una, delegar con motivo y token,
o respetar los límites de paneles, fan-out y profundidad. Un agente que recibe la
CLI sin instrucciones adivina comandos o inventa límites.

La pieza que faltaba era una skill de primera parte, versionada con el binario,
que se pueda publicar y actualizar sin copiar Markdown a mano ni tocar el
`AGENTS.md` del proyecto.

## Decisión

1. **Fuente built-in en el binario.** `harpe_skills` expone `builtin_skill()`,
   `builtin_markdown()`, `builtin_matches()` y `BUILTIN_ID = "harpe"`; el id es
   fijo, la fecha se pone al escribir y queda fuera de la comparación. El único
   comando nuevo es `harpe skills builtin [--apply] [--force]`.
2. **Dry-run por defecto.** Sin `--apply` imprime un JSON con `id`, `target` y
   `body_chars` (1363); no escribe nada. `--apply` crea `.harpe/skills/harpe.md`
   con la fecha del día.
3. **Idempotencia y force.** Una segunda corrida sin cambios imprime
   `sin cambios`. Si la fuente fue editada a mano, falla y pide `--force`; con
   `--force` escribe un backup `harpe.md.harpe-backup` antes de reemplazar. Un
   archivo ajeno sin el formato de skill también se rechaza y sólo se reemplaza
   con `--force` y backup. El backup no rota en un segundo `--force`: conserva el
   más antiguo, por diseño de `harpe_guard::backup`.
4. **Contenido acotado y verificable.** 1648 caracteres de fuente y 1363 de
   cuerpo, sin controles ni secretos, en seis bloques: Cuándo usarla, Leer, Crear
   y cerrar, Delegar, Límites y Reglas. Menciona 13 comandos
   (`server list`, `server stats`, `server new`, `server close`,
   `delegate plan`, `delegate apply`, `server delegate`, `delegate list`,
   `delegate value`, `delegate remove`, `delegate prune`, `workflow state`,
   `tasks update`).
5. **Límites derivados del motor.** `MAX_PANELS=3`, `FAN_MAX=3` y `MAX_DEPTH=2`
   se interpolan con `format!` desde `harpe_delegate`; la skill no puede quedar
   desactualizada si cambian.
6. **Publicación con la maquinaria existente.** `harpe skills install --apply`
   instala en `.opencode/skills/harpe/SKILL.md` con frontmatter `name` y
   `description`, sello de Harpe y backup; `harpe skills render harpe` coincide
   byte a byte con lo instalado y `registry --context general` la lista con 1363.
   No cambia `AGENTS.md`: sólo aparecen la fuente y el `SKILL.md`.
7. **Superficie CLI existente.** No se agrega `--json` ni otra bandera: el
   dry-run ya imprime JSON y el resto reutiliza `skills install`, `render`,
   `registry` y la guarda de backups.

## Alcance explícito

- Un solo comando nuevo (`skills builtin`); no hay subcomando de borrado ni de
  actualización automática.
- No se toca `AGENTS.md` ni la configuración de ningún agente.
- No se agregan dependencias: la skill viaja en el binario.
- No se inventan comandos ni límites: se validan contra `BUILTIN_COMMANDS` y
  `harpe_delegate`.
- El backup no rota y no se persiste ningún secreto.
- Sin daemon, protocolo, modelo, hooks ni configuración global nuevos.

## Tests

- `harpe-skills` 4/4 unitarios, incluido el contrato de forma estable y de los
  13 comandos.
- `crates/harpe-tui/tests/skill_harpe.rs` NUEVO, 5/5: dry-run JSON, `--apply`,
  segunda corrida idempotente, fuente editada sin y con `--force` más backup,
  archivo ajeno rechazado, e instalación/render/registry.
- `verify-all` pasa de 114 a 115 targets y queda en verde, `Failed: 0`.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings` y
  `build --release` en verde.

## Verificación (Windows, 2026-12-02)

- `harpe skills builtin` → `{"body_chars":1363,"id":"harpe","target":".harpe/skills\\harpe.md"}`;
  `--apply` escribe la fuente con la fecha del día; la segunda corrida dice
  `sin cambios`.
- Editar la fuente a mano → error que pide `--force`; con `--force` aparece
  `harpe.md.harpe-backup`.
- `harpe skills install --apply` → `.opencode/skills/harpe/SKILL.md` con
  frontmatter y sello; `render harpe` coincide byte a byte;
  `registry --context general` lista `harpe` con 1363 caracteres. Editar el
  `SKILL.md` falla sin `--force`; con `--force` reemplaza y deja
  `SKILL.md.harpe-backup`. Un archivo ajeno se rechaza y se reemplaza con
  backup.
- Humo real con OpenCode en un temporal con la skill instalada:
  `opencode run --auto -m opencode-go/deepseek-v4.1-flash` leyó la skill, corrió
  `harpe server list --pipe …` y devolvió las sesiones y los límites 3/3/2. El
  modelo por defecto (`beam-contributor`) no arranca por política de privacidad
  de la cuenta; se usó `opencode-go`.
- `verify-all` 115/115.

## Consecuencias

- Un agente puede orquestar Harpe con una skill versionada, sin copiar comandos
  ni límites a mano.
- La fuente es reproducible y verificable: dry-run, idempotencia, `--force` con
  backup y sello en el `SKILL.md` instalado.
- Los límites viajan con el binario; un cambio en `harpe_delegate` se refleja al
  regenerar la skill.
- La instalación sigue siendo explícita: nada se escribe sin `--apply` ni se
  sobrescribe una edición sin `--force`.
- Si el flujo crece, la skill y su contrato de comandos deben actualizarse en la
  misma pieza.
