# 0196 — PRs e issues por proyecto en la home

Fecha: 2026-12-13
Estado: implementado; commiteado en `8643183` + `e69e226` + `1595c0b` + `ffb0df0` + `42bbbae`

Base: `beafa94` (0.32.0 publicada).

## Contexto

`/api/github` (`harpe-github/v1`) devolvía, por proyecto, un solo PR: el abierto
más reciente, con sus checks y su revisión. Alcanzaba para la línea de la
cabecera, pero no para ver qué más hay abierto ni qué issues esperan. La pieza
pide listas cortas por proyecto sin romper a los clientes que ya leen `pull` y sin
sumar una llamada a `gh` por proyecto.

El presupuesto ya era el punto más ajustado: ocho proyectos con `git config`
lento y un batch de GraphQL no entran cómodos en 2,5 s. La decisión no podía ser
“pedir todo”: había que elegir qué pedir y cómo degradar.

## Decisión

### 1. Aditivo dentro de `v1`, no un `v2`

La respuesta suma campos y no quita ni renombra nada: `pull` sigue igual y el
schema sigue siendo `harpe-github/v1`. Un `v2` habría obligado a versionar el
cliente y la página, y no hay cambio incompatible que lo justifique. Un cliente
viejo que deserializa con campos conocidos ignora `pulls`, `issues` y los totales.

### 2. Arrays con totales, no mapas

`pulls` y `issues` son arrays en el orden que devuelve GitHub (`UPDATED_AT DESC`),
no objetos indexados por número: el orden es información y el array evita
duplicados y claves raras. Cada ítem lleva `number`, `title` y `url`; los PRs
suman `draft`. Los títulos pasan por el mismo saneo de siempre (controles fuera,
120 caracteres con `…`) y pueden ser `null`. La URL sólo se conserva si empieza
con `https://github.com/`, mide hasta 512 y no tiene controles; cualquier otra
—otro host, `http`, ausente— es `null` y la UI muestra texto sin enlace. Así la
página nunca pinta un link ajeno.

Los totales vienen de `totalCount` y `*_truncated` se calcula como
`total > devueltos`. Es la forma honesta de decir “hay más” sin paginar.

### 3. Cinco y cinco, sin labels

`list` pide 5 PRs abiertos; `issues`, 5. No se piden labels ni autores: no hacen
falta para reconocer la fila y cada campo extra se paga en el batch. Los totales
y `truncated` cubren el resto de la información: la lista es un vistazo, no un
inventario.

### 4. Error anidado sólo para issues

Si GraphQL devuelve un error cuyo `path[1]` es `issues`, sólo esa lista se
degrada: la fila queda `ok` con `issues_error` (el vocabulario de estados de
siempre: `rate`, `sin permiso`, `error`, …) y conserva `pull` y `pulls`. El
reporte se marca `partial`. Cualquier otro error bajo el alias falla la fila
entera, como antes. La razón es que los issues son la parte menos crítica del
bloque: no vale perder el PR por ellos. La UI convierte el error en una nota
`<proyecto>: issues <estado>` y no inventa filas.

### 5. Un `repository` por proyecto con tres campos

La query arma, por alias, un solo `repository` con `list`, `detail` e `issues`.
`list` es `pullRequests(first: 5)` sin `commits`, `statusCheckRollup` ni
`contexts`; `detail` es `pullRequests(first: 1)` con los checks y
`contexts(first: 10)`; `issues` es `issues(first: 5)`. Todo viaja en la misma
`gh api graphql` por refresh, con `orderBy UPDATED_AT DESC` y `totalCount`.

Pedir los checks de los cinco PRs multiplicaría el costo y no hay dónde
mostrarlos: la línea de la cabecera sólo habla del más reciente. Por eso el
detalle sigue siendo uno, y ahora pide 10 contextos en vez de 20; si
`pageInfo.hasNextPage` viene en `true`, `checks.truncated` lo dice.

### 6. El bloque en la columna derecha, on demand

El bloque «PRs e issues» vive en la columna derecha, en la pestaña evidencia:
PRs primero y issues después, del proyecto activo; si no hay activo y hay un
solo proyecto, ése; si no, todos, con el nombre del proyecto en cada fila. El
estado vacío es explícito (`sin PRs ni issues abiertos`).

El poll de 5 s no lo repinta: sólo actualiza la línea del PR, las filas en
memoria que usará la próxima pintura y los avisos. El bloque se repinta con `r`
(que fuerza `?refresh=1`) y al cambiar de proyecto, con una firma del contenido
para no destruir el foco si nada cambió. La idea es que una lista no parpadee
cada 5 s ni gaste repintados inútiles.

Los enlaces sólo se crean si la URL pasó la validación del servidor, con
`target="_blank"` y `rel="noopener noreferrer"`. A 390 px el bloque se oculta
junto con bandeja y tareas, y sigue visible en evidencia.

### 7. Presupuesto 4,2 s / 4,0 s, con un techo explícito

El total sube a 4,2 s y el proceso `gh` a 4,0 s; la elegibilidad sigue con 500 ms
y la reserva con 50 ms. La justificación es medida, no teórica: con 8 proyectos
cargados el batch se midió en `2,87 s (7 ok, 1 deadline)`, `3,22 s (8 ok)` y `3,23 s (7 ok, 1 deadline)`.
Los `deadline` de esas corridas fueron de una fila por el sondeo de remoto de
300 ms por repo, no por el techo del batch; 4,2 s es el techo fijado para esa
carga, sin dejar la request sin límite. No se sube más: un presupuesto que crece
con cada feature deja de ser un presupuesto.

El costo aceptado es un `deadline` cuando una corrida pasa el techo: esa fila
queda `deadline`, el reporte `partial`, y con menos proyectos o con la caché el
bloque funciona. El tope de ocho proyectos y la caché de 60 s no cambian.

## Alcance

- Campos nuevos en una respuesta existente; sin endpoint, flag ni comando nuevo.
- Un bloque de UI en la home y su hoja de estilos.
- Fuera de alcance: paginar listas, pedir labels o autores, abrir PRs o issues
  desde la home, escribir en GitHub y cambiar `PROTOCOL`.

## Tests y verificación (Windows, 2026-12-13)

`verify-all` **160/160**; `--lib` 418; `--test serve` 68; `--test home_ui` 49;
`--test layout_store` 7.

- `github`: query con un solo `repository` por proyecto y los tres campos; `list`
  sin `commits`/`rollup`/`contexts`; `detail` con `contexts(first: 10)`; dos
  `totalCount`; parseo de listas con totales, `truncated`, borrador, URL válida y
  URL ajena descartada; error bajo `issues` conserva la fila y error bajo
  `detail` la falla; el runner recibe sólo lo que queda del presupuesto y ocho
  proyectos lentos paran en elegibilidad con la reserva intacta.
- `serve`: la respuesta batcheada trae listas, conserva el PR y degrada sólo la
  conexión de issues con `partial`; el gate, la caché y el token no cambian.
- `home_ui`: PRs y después issues con enlace a GitHub, `target` y `rel`; texto sin
  enlace cuando la URL no sirve; estado vacío; nota de issues degradadas; a 390 px
  oculto con bandeja y tareas y visible en evidencia.

## Consecuencias

- La home deja de mostrar sólo el PR más reciente: hay un vistazo de lo abierto
  sin salir a GitHub, y los enlaces permiten profundizar.
- La respuesta sigue siendo una sola llamada y un solo schema: no hay un `v2` ni
  un endpoint extra que mantener.
- El bloque no participa del poll, así que las listas no generan tráfico ni
  repintados constantes.

## Límites

- **8+ proyectos cargados.** El batch se midió en `2,87 s (7 ok, 1 deadline)`,
  `3,22 s (8 ok)` y `3,23 s (7 ok, 1 deadline)`. Los `deadline` fueron de una fila
  por el sondeo de remoto de 300 ms por repo, no por el techo del batch; el techo
  de 4,2 s sigue siendo el límite del proceso completo (si una corrida lo pasa,
  la fila restante queda `deadline` y el reporte `partial`). No se sube más el
  presupuesto.
- **Listas cortas.** 5 PRs y 5 issues por proyecto, sin labels ni autores;
  `pulls_total`/`issues_total` y `*_truncated` son el resto.
- **Sólo el PR más reciente trae checks.** Los cinco de la lista no piden
  `statusCheckRollup`.
- **Textos y URLs acotados.** Título hasta 120 caracteres; URL sólo
  `https://github.com/…` de hasta 512; el resto es texto.
- **Issues puede degradarse sola.** Con `issues_error`, la fila conserva el PR y
  `partial` queda en `true`; la nota lo dice por proyecto.
- **Sin paginado ni escritura.** No se abren PRs ni issues desde Harpe y no se
  comenta nada.
