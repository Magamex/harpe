# 0077 — Filtro por delegación

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `a343c75`

## Contexto

`0074` y `0076` hicieron visible el flag `delegated` en el picker y en la barra
lateral, pero no se podía preguntar por él. Con paneles humanos y delegados en
la misma lista, `estado:bloqueado` o `d:valio` no separaban la condición de
confianza; el operador tenía que mirar el marcador fila por fila. Los seis
prefijos de `0064` no cubrían este campo.

## Decisión

1. **Nuevo prefijo declarado `delegado:`.** Es el séptimo prefijo y se suma a
   `estado:`, `flujo:`, `paso:`, `rev:`, `a:` y `d:`. Acepta `si`/`sí`/`yes`/
   `true` para paneles delegados y `no`/`false` para humanos; cualquier otra
   needle no coincide, como en `d:`.
2. **Lee el flag, no la traza.** `AgentRow.delegated` viene de
   `SessionInfo.delegated` (`0076`); el picker lo rellena desde el mismo flag
   (`0074`). No se consulta el token, el motivo, el worktree ni la tarea.
3. **Se compone como cualquier cláusula.** Funciona con Y, con prefijos
   repetidos, con needles declaradas y con negación (`-delegado:si`); una needle
   vacía no restringe. Mayúsculas y acentos se normalizan como en el resto del
   parser.
4. **La ayuda lo nombra sin crecer.** La línea de evidencia de la barra lateral
   pasa a `rev:/a:/d: evidencia; delegado: si/no`; la tabla conserva 14 líneas.
   El picker hereda la misma gramática sin cambios propios ni teclas nuevas.

## Alcance explícito

- `delegado:si` significa «el flag está activo», no «tiene token en este mux»;
  un panel delegado sin token no llega al picker y la barra lateral sí lo marca.
- No se muestra ni se filtra por motivo, profundidad, worktree, candidato o
  tarea; eso sigue en `harpe delegate` y el detalle del panel.
- No cambia el daemon, el protocolo, `session.list`, el orden, el scroll, la
  copia ni el cierre.
- `--plain` conserva el marcador y el filtro, porque la delegación no es estado
  de agente.

## Tests

- `agents_filter.rs` pasa de 25 a 26 contratos: `delegado:si`, alias
  `DELEGADO:SÍ`, `delegado:no`, needle desconocida y `-delegado:si`.
- `picker_filter.rs` pasa de 30 a 31: el mismo flag sobre el motor compartido.
- `agents_help.rs` y `keys_cli.rs` comprueban `delegado:` en la tabla común;
  la barra lateral sigue bajo 14 líneas.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all.ps1` en verde (`OK targets: 103`,
  `Failed targets: 0`).

## Verificación (Windows, 2026-11-30)

- PTY real con un panel humano `PARENT` y un panel delegado `DELEG` creado por
  `server delegate` con su token: `/delegado:si` → `?1/1` con la fila
  `[delegado]`; `/delegado:no` → `?1/1` con `PARENT`; `/-delegado:si` → `?1/1`
  con `PARENT`.
- `Prefijo+d` desadjuntó. El daemon privado, la terminal de verificación y el
  directorio aislado bajo `target/` quedaron cerrados y borrados.

## Consecuencias

- El parser declara ahora siete prefijos; cualquier lista de prefijos en ayuda,
  README o tests debe incluir `delegado:`.
- El filtro no necesita leer tokens: el flag ya viaja en `SessionInfo`.
- `0077` no reescribe `0064`: la sintaxis compuesta y la negación son las
  mismas; sólo se añade un campo declarado.
