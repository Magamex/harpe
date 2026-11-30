# 0071 — Negación en filtros

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `0c2db93`

## Contexto

Desde `0064`, una consulta compone cláusulas con Y. Faltaba excluir: «las que
están hechas **y no** tienen revisión apagada», «las que tienen hallazgos altos
**sin** anotaciones bajas». El usuario ya podía escribir `rev:off` para pedir
justo lo apagado, pero no lo contrario. La barra lateral y el picker comparten
`filter_indices`, así que la sintaxis debía resolverse una sola vez.

## Decisión

1. **Un guion delante de un prefijo declarado excluye.** `-rev:off`,
   `-a:alto`, `-estado:done` restan las filas que cumplen esa cláusula. Los seis
   prefijos son los mismos de `0064`; no hay prefijos nuevos.
2. **El guion sólo cuenta delante de un prefijo declarado.** `-foo:codex` y
   `-texto` siguen siendo texto libre literal, igual que una ruta con guiones o
   un comando como `cmd.exe -c`. `-` solo tampoco se interpreta.
3. **La gramática compuesta se mantiene.** Los espacios siguen uniendo con Y;
   repetir un prefijo exige todas sus cláusulas, ahora con negación
   independiente (`a:alto -a:bajo` = tiene alto y no tiene bajo); las needles
   multi-palabra declaradas se absorben igual después del guion
   (`-d:no valió`, `-flujo:necesita decision`). Una needle vacía, como `-rev:`,
   no restringe: no debe excluir todo por accidente.
4. **Una sola implementación.** `FilterClause` guarda `negated` y
   `filter_indices` aplica `matched != negated`. La barra lateral y el picker
   heredan la sintaxis sin cambios propios. La ayuda de agentes y la línea del
   picker dicen `- excluye`; `harpe keys` las lee de la misma tabla.

## Alcance explícito

- No hay negación de texto libre ni de frases: `-codex` busca el literal
  `-codex`, no excluye las filas que contienen `codex`.
- No hay OR, paréntesis ni precedencia; todas las cláusulas siguen pesando
  igual.
- La negación es sobre el campo derivado, no sobre el estado del proceso: un
  panel `off` no tiene `a:alto`, así que `-a:alto` lo conserva; `-rev:off` sí lo
  excluye porque su revisión es `off`.
- No cambia el daemon, el protocolo, los archivos, el orden del picker ni las
  notificaciones; sólo filtra filas.

## Tests

- `agents_filter.rs` pasa de 22 a 25 contratos: exclusión simple, AND con una
  cláusula negada, prefijo desconocido con guion literal, needle vacía negada y
  needle multi-palabra negada.
- `picker_filter.rs` pasa de 21 a 22: `-rev:off`, `-d:no valió`, `-rev:` y el
  literal `-foo:codex` sobre el mismo motor compartido.
- `help_overlay.rs` y `keys_cli.rs` comprueban `- excluye` en las tablas
  compartidas.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all.ps1` en verde (`OK targets: 103`,
  `Failed targets: 0`).

## Verificación (Windows, 2026-11-30)

- PTY real con tres sesiones y perfil mixto (dos paneles `equilibrado` con
  revisión alta y anotaciones alto+bajo, uno `off`):
  `/-rev:off` → `?1/2`; `/-a:alto` → `?1/1` (sólo el panel `off`);
  `/-rev:` → `?1/3`; `/-d:sin delegaciones` → `?1/1` (el panel `off`).
- `harpe keys --view mux` mostró `en picker / filtra (Y) · - excluye · n · y/c`
  y `--view agents` mostró `filtra; prefijos con espacio (Y) · - excluye`.
- `Prefijo+d` desadjuntó. El daemon privado, la terminal de verificación y el
  directorio aislado bajo `target/` quedaron cerrados y borrados.

## Consecuencias

- Cualquier prefijo declarado nuevo obtiene negación gratis; sólo debe
  resolverse en `matches_filter` y aparecer en la ayuda.
- Una needle vacía ya no crea una cláusula. El comportamiento visible de
  `estado:` y compañía no cambia (no restringía), pero una negación vacía
  tampoco oculta todo.
- `0071` no reescribe `0064`: la composición con Y, el texto libre agrupado y
  las needles multi-palabra siguen siendo las mismas; sólo se añade el guion
  delante de un prefijo declarado.
