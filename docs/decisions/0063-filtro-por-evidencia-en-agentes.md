# 0063 — Filtro por evidencia en la barra lateral de agentes

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `46da91e`, `2f11792` y `4702a61`

## Contexto

La barra de `harpe agents` ya muestra tres marcadores derivados de archivos:
`rev:<nivel>` (`0026`), `a:<n>` (`0037`) y `d:<n>` (`0038`). Con `0061` se
puede filtrar por estado del detector, flujo y paso, pero no por esa evidencia:
para encontrar los paneles con revisión alta, con hallazgos `alto` o con una
delegación que rindió, hay que recorrer la lista y leer el detalle uno por uno.

Los tres datos ya están en `AgentRow`, con el filtro del perfil aplicado. No
hace falta leer archivos de nuevo, preguntarle al daemon ni escribir nada: el
filtro sólo necesita preguntar por campos que la barra ya tiene.

## Decisión

1. **Tres prefijos declarados, con el nombre del marcador.** `rev:` consulta el
   nivel (`alto`, `medio`, `pasivo`, `off`, `error`); `a:` consulta si hay
   hallazgos `alto`, `medio` o `bajo`, y `d:` si hay `valio`, `no_valio`,
   `incierto`, `aplicar`, `lanzar`, `resultado`, `cerrar` o `eventos`. `off`,
   `sin` y `error` son estados declarados de cada pieza. La comparación sigue
   siendo literal, sin mayúsculas y acotada a los 64 caracteres de `0060`.
2. **Se pregunta por presencia, no por texto libre.** `a:alto` significa «hay
   al menos un hallazgo alto», no «el número 1 aparece en el detalle». `rev:`
   busca dentro de la etiqueta del nivel; `d:` usa los nombres del análisis de
   valor de `0030`/`0036`. Una palabra no declarada no coincide con nada: no se
   busca en notas, lentes, rutas, hashes ni tokens.
3. **El perfil manda.** Cada fila recibió su evidencia filtrada por
   `review_required` o `notices` en `0026`/`0037`/`0038`. Un panel `off` no
   coincide con `rev:alto`, `a:alto` ni `d:valio`; sí con `rev:off`, `a:off` y
   `d:off`. El estado del PTY permanece intacto.
4. **La evidencia se reengancha antes de recalcular.** `replace_rows` reconstruye
   las filas y recalcula el filtro con los valores por defecto; después el bucle
   vuelve a adjuntar revisión, anotaciones y traza. Cada `update_*` refresca la
   visibilidad al terminar, para que el filtro vea el estado de ese poll y no
   el de la fila recién creada.
5. **Ayuda y volcado no divergen.** La línea nueva vive en
   `harpe-client::help`, la misma tabla que dibuja el `?` del sidebar y que
   imprime `harpe keys --view agents`. Sin daemon, protocolo, hooks,
   configuración global, escritura, dependencias ni llamada a modelo.

## Alcance explícito

- Los prefijos filtran filas; no cambian la revisión, las anotaciones, la traza,
   el detector ni el workflow. `Enter` sigue siendo la única acción que adjunta.
- `rev:` no busca el hash del candidato. `a:` y `d:` no buscan notas, rutas,
   worktrees ni hashes: ésos siguen sin cruzar al filtro.
- `sin` es el estado «sin hallazgos» o «sin eventos»; `off` es el estado del
   perfil. No se unifican porque responden a preguntas distintas.
- Los prefijos de `0061` (`estado:`, `flujo:`, `paso:`) y el filtro literal de
   `0060` siguen igual. Un prefijo desconocido, como `foo:codex`, sigue siendo
   texto libre.

## Tests

- `agents_filter.rs` pasa de 14 a 18 contratos: niveles de `rev:` con `off` e
  palabra desconocida, severidades presentes de `a:` con `sin` y desconocida,
  veredictos de `d:` con `sin` e `incierto`, y refresco de la visibilidad cuando
  se reengancha la evidencia tras un poll.
- Tests primero: los cuatro contratos nuevos fallaron antes de la
  implementación (`left: []`, `right: [0]`) porque los prefijos se buscaban como
  texto libre.
- `agents_help.rs` sigue en 14 líneas y ahora nombra `rev:`, `a:` y `d:`.
  `keys_cli.rs` comprueba los mismos tres tokens en el volcado real.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all.ps1` (`OK targets: 101`, `Failed targets: 0`)
  en verde.

## Verificación (Windows, 2026-11-30)

- PTY real con un daemon privado (`\\.\pipe\harpe-agents-evidence`), tres
  sesiones `cmd.exe`, un repositorio temporal con `auth.rs` modificado
  (revisión `alto`), `review-findings.json` con un hallazgo `alto` y otro
  `bajo`, `delegations.jsonl` con un veredicto `valio`, y `profile.json` con un
  panel en `off`.
- El detalle mostró `revisión: alto · 2 lentes · 2 señales · independiente`,
  `anotaciones: 2 hallazgos · 1 alto · 0 medio · 1 bajo` y
  `delegación: 1 eventos · 1 resultado · 1 valio`.
- Con la barra `/`: `rev:alto` → `?1/2`, `rev:off` → `?1/1`, `a:alto` → `?1/2`,
  `a:medio` → `?0`, `a:off` → `?1/1`, `d:valio` → `?1/2`, `d:incierto` → `?0`,
  `d:off` → `?1/1` y `rev:raro` → `?0`. `REV:ALTO` y `D:VALIO` dieron los
  mismos resultados que en minúsculas.
- `harpe keys --view agents` imprimió `rev:/a:/d:  filtrar por evidencia de
  archivos`. El daemon privado, la terminal de verificación y el directorio
  aislado bajo `target/` quedaron cerrados y borrados.

## Consecuencias

- `matches_filter` es ahora el único lugar donde se decide qué campo busca cada
  prefijo; cualquier campo nuevo debe declararse allí, en `split_filter_query` y
  en la ayuda, no en el bucle interactivo.
- Los `update_*` de evidencia ya no sólo pintan el detalle: también refrescan la
  visibilidad del filtro. Si se añade una nueva pieza por archivo, su `update`
  debe hacer lo mismo o el filtro quedará un poll atrás.
- `a:sin` y `d:sin` significan «sin archivo de evidencia», no «panel sin
  evidencia por perfil». Para ése está `off`; la distinción es deliberada y está
  cubierta en la verificación PTY.
