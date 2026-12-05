# 0162 — Bots con rol y arranque manual

Fecha: 2026-12-05. Repo `91539e5`, 152 targets. Sin red. Sin dependencias nuevas.

## Contexto

`workflow.json` ya ajusta el flujo. La 0.5c suma `bots.json`: una lista de
sesiones declaradas (nombre, rol, argv y cwd) que una persona arranca a mano
desde `/config`. No hay autoarranque, worktree, delegación, conectores ni
llamadas al modelo.

## Esquema

`bots.json` (`harpe-bots/v1`, máx. 16 KB, máx. 20 bots, `deny_unknown_fields`):

```json
{
  "schema": "harpe-bots/v1",
  "bots": [
    {
      "id": "reviewer",
      "name": "Reviewer",
      "role": "reviewer",
      "command": "opencode",
      "cwd": ".",
      "provider": "reviewer",
      "memory": true
    }
  ]
}
```

- `id`: `[a-z0-9-]{1,32}`, único. `name`: 1..=40.
- `role`: `planner | implementer | reviewer | tester`.
- `command`: 1..=300, sin controles; se parte con
  `harpe_tui::command::split_command_line` (comillas, sin shell). 1..=16
  argumentos, cada uno ≤200.
- `cwd` opcional: relativo, 1..=200; debe existir, ser directorio y quedar
  dentro del proyecto tras canonicalizar (un symlink o junction que escape se
  rechaza).
- `provider` opcional: debe existir como rol `worker`/`reviewer` válido en
  `providers.json`. Si el archivo falta, no lo declara o está roto, el bot no
  arranca; la lista sigue mostrándose con un error acotado.
- `memory`: bool, default `false`.

## Arranque

- `POST /api/bots/<id>/start` exige `--allow-start`, token y `Origin` igual que
  el `PUT` de configuración. Sin flag: 403. Bot desconocido: 404. Bot inválido:
  400. Daemon caído: 409. La respuesta es `{ "id": "<sesión>" }`.
- El comando ya partido se pasa a `session.create` con `cwd` canónico y
  120×50. Con `memory:true` se inyecta el digest de `<dir>/memory` con el mismo
  presupuesto 10/4000 del CLI.
- La sesión no tiene worktree ni token de panel: es una sesión normal del
  daemon y sobrevive al cierre de la pestaña. Se abre en
  `/terminal?session=<id>`.

## Seguridad

- `--allow-start` es independiente de `--allow-write`: escribir configuración
  no autoriza a crear procesos.
- El id del bot nunca se usa como componente de ruta; la ruta es siempre
  `<dir>/bots.json`.
- No hay shell: un comando mal escrito arranca un proceso inútil y el error lo
  muestra la sesión, no Harpe.
- La lista de `/api/bots` publica sólo `id`, `name`, `role` y `provider`; nunca
  el comando, el cwd, tokens ni contenido de archivos.
- No se leen tokens ni se prueba la red del provider.

## Límites

- No hay worktree, `delegate`, `--allow-start` implícito, autoarranque,
  conectores, agenda, modelos ni cierre de sesiones desde la UI.
- Los bots se editan como JSON; no hay formulario.
- `/config` suma `bots` como séptimo archivo de la allowlist.

La 0.5c deja **42 piezas** y **153 targets**.
