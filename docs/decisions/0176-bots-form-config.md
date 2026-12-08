# 0176 - Crear y editar bots desde `/config` (0.12)

Fecha: 2026-12-08
Estado: **decidida**; en implementación para 0.12.0

## Contexto

`bots.json` ya se edita como texto en `/config`, y el panel lista los bots y
permite arrancarlos (`--allow-start`). La visión del producto pide "bots para
configurar o crear uno nuevo" de forma cómoda; editar JSON a mano no lo es.

## Decisión

1. **Formulario guiado en el panel de bots**, sin un camino de escritura nuevo:
   - Campos: `id`, `name`, `role` (planner/implementer/reviewer/browser-tester),
     `command`, `cwd` (opcional), `provider` (opcional), `memory` (booleano).
   - "agregar al editor" compone/actualiza `bots.json` en el textarea (conserva
     los bots existentes, valida id único y límites), lo pretty-printea, marca
     el editor como sucio y avisa "revisá y guardá".
   - "editar" en un bot listado carga sus campos en el formulario; "quitar" lo
     saca del textarea (no del archivo hasta guardar).
   - El guardado sigue siendo el botón existente (`PUT /api/config/bots`, con
     `--allow-write`, validación, guard y backup). Sin `--allow-write`, los
     botones de composición quedan deshabilitados.
2. **Arrancar sigue igual**: el botón de start sólo con `--allow-start`, con el
   POST existente y confirmación.
3. **Sin secretos**: el formulario no pide tokens ni claves; `provider` es un
   nombre declarado, no una credencial.
4. **Versión 0.12.0** después de verificar.

## Contrato de tests

- Compositor puro en Rust (como `compose_provider`): dado un `bots.json` v1,
  agrega un bot nuevo; conserva los demás; id duplicado → error; rol inválido →
  error; límites de id/name/command; JSON inválido → plantilla v1.
- Editar reemplaza por id; quitar elimina sólo ese id.
- `validate_text("bots", ...)` acepta el resultado del compositor.
- `/config` contiene el formulario y `config.js` referencia el compositor; sin
  `--allow-write` los controles quedan deshabilitados.
- No escribe: el clic no hace PUT; tras interactuar, `bots.json` mantiene su
  hash y `git status` queda limpio.
- Start existente sin `--allow-start` → 403 (test ya existente).

## Límites

- No elige modelo ni valida que el comando exista; el schema y el daemon ya
  acotan argv/roles.
- No borra el archivo ni arranca solo; una persona guarda y arranca.
- La home unificada (árbol + terminal + bots) queda para 0.13.
