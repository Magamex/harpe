# 0064 — Filtros compuestos en la barra lateral de agentes

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `96f93f5`

## Contexto

Los filtros de `0060` a `0063` aceptan una sola pregunta por consulta: texto
libre, `estado:`, `flujo:`, `paso:`, `rev:`, `a:` o `d:`. En una barra con
muchos agentes, la pregunta útil suele ser compuesta: «los que están hechos **y**
tienen revisión alta», o «los que tienen hallazgos altos **y** una delegación que
rindió». Todos esos campos ya están derivados en `AgentRow`, así que no hace
falta preguntarle nada al daemon ni leer archivos de nuevo.

Antes no se podía encadenar un prefijo con otro: el segundo se interpretaba
como texto libre.

## Decisión

1. **Espacios separan cláusulas; todas se cumplen.** `estado:done rev:alto` es
   AND, no una sustitución. Los seis prefijos declarados siguen siendo los
   mismos y se comparan sin distinción de mayúsculas. Repetir un prefijo también
   exige todas sus cláusulas: `a:alto a:bajo` pide ambos severidades presentes,
   no la última. Un prefijo con needle vacía, como `estado:`, no restringe.
2. **El texto libre se agrupa en una sola cláusula.** `cmd.exe /c codex estado:done`
   busca la frase `cmd.exe /c codex` en id, etiqueta o comando, igual que en
   `0060`. Un prefijo desconocido no se interpreta ni se descarta: `foo:codex`
   sigue siendo texto literal y se une con Y a las demás cláusulas. Esto también
   conserva rutas con dos puntos como `D:\repo`.
3. **Se conservan las needles multi-palabra declaradas.** Una tabla pequeña
   absorbe el siguiente token sólo para `flujo:necesita decision`,
   `rev:sin candidatos`, `a:sin anotaciones`, `d:sin delegaciones` y
   `d:no valió`. No se añade comillas, escape ni normalización general de
   acentos: lo no declarado sigue siendo literal.
4. **La geometría no cambia.** El tope de 64 caracteres de `0060`, el marcador
   `?i/n`, la selección anclada por id y el consumo de `j`/`k` como texto con la
   barra abierta siguen intactos. La ayuda y `harpe keys --view agents` leen la
   misma línea de `harpe-client::help`, que ahora dice `(Y)`.
5. **Sin efectos externos.** El filtro sólo escoge filas; no cambia el detector,
   el workflow, los perfiles, la evidencia ni el detalle. No hay daemon,
   protocolo, hooks, configuración global, escritura, dependencias ni llamada a
   modelo.

## Alcance explícito

- No hay precedencia entre prefijos: todas las cláusulas tienen el mismo peso.
  Una consulta sin coincidencias deja `?0` y ninguna fila adjuntables, como en
  `0060`.
- `rev:alto a:alto` exige revisión alta **y** un hallazgo alto; un panel `off`
  no coincide con ésas, pero sí con `rev:off a:off`.
- La tabla de continuaciones es el único lugar donde una needle puede tener
  espacio. Si mañana aparece otra frase declarada, se añade ahí y en su
  `matches_*`, no relajando el parser.
- `flujo:decision` y `paso:decidir` de `0061` siguen funcionando con una sola
  palabra.

## Tests

- `agents_filter.rs` pasa de 18 a 22 contratos. Los nuevos cubren AND entre
  prefijos, AND con texto libre, prefijo desconocido literal dentro de una
  consulta compuesta, repetición del mismo prefijo, needle vacía y las cinco
  needles multi-palabra declaradas dentro de una consulta compuesta.
- Tests primero: los cuatro contratos nuevos fallaron antes del parser
  (`left: []`, `right: [2]`; `left: [0, 1, 2]`, `right: [0]`) porque la consulta
  completa se buscaba como texto libre.
- `agents_help.rs` y `keys_cli.rs` comprueban la nueva línea compartida, con
  `prefijos con espacio (Y)`, sin subir el número de líneas de la ayuda.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all.ps1` (`OK targets: 101`, `Failed targets: 0`)
  en verde.

## Verificación (Windows, 2026-11-30)

- PTY real con un daemon privado (`\\.\pipe\harpe-agents-composite`), tres
  sesiones `cmd.exe`, un repositorio temporal con `auth.rs` modificado
  (revisión `alto`), `review-findings.json` con un hallazgo `alto` y otro
  `bajo`, `delegations.jsonl` con un veredicto `valio`, y `profile.json` con
  proyecto `minimo` y paneles `equilibrado`, `off` y `equilibrado`.
- Los títulos mostraron `foo:codex rev:alto a:2 d:1` en los paneles activos y
  `revisión: off`, `anotaciones: off`, `delegación: off` en el panel `off`.
- Con la barra `/`: `rev:alto` → `?1/2`; `rev:alto a:alto d:valio` → `?1/2`
  y `↓` → `?2/2` con el detalle del tercer panel; `REV:ALTO A:ALTO` → `?1/2`;
  `s1.cmd rev:alto` → `?1/1`; `s2.cmd rev:off` → `?1/1`; `s3.cmd rev:alto` →
  `?1/1`; `s2.cmd rev:alto` → `?0`; `foo:codex rev:alto` → `?1/1`;
  `foo:codex rev:off` → `?0`; `foo:codex rev:alto a:bajo` → `?1/1`.
- `harpe keys --view agents` imprimió
  `/             filtrar filas; prefijos con espacio (Y)`. El daemon privado,
  las terminales de verificación y el directorio aislado bajo `target/` quedaron
  cerrados y borrados.

## Consecuencias

- `split_filter_query` devuelve ahora una lista de `FilterClause` y
  `AgentFilter::recompute` aplica `all`. Cualquier prefijo nuevo debe declararse
  en `declared_prefix` y resolverse en `matches_filter`, además de aparecer en
  la ayuda.
- `0060` sigue siendo el registro del filtro literal, `0061` el de los prefijos
  de estado, `0063` el de los prefijos de evidencia y `0064` el de la
  composición. Ninguno se reescribe: la sintaxis nueva se apoya en field
  existentes.
- Si algún día se necesita OR entre cláusulas, debe ser una sintaxis declarada
  nueva con su propio contrato; no se puede improvisar cambiando el significado
  de un espacio.
