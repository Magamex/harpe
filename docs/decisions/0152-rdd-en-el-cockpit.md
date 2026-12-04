# 0152 — RDD en el cockpit

Fecha: 2026-12-04
Estado: implementado; verificado y commiteado en `7a3da49` + `bb0a12a`/`4ca2114`/`80cf02c`

## Contexto

O3a dejó congelar y acusar en la CLI, pero el mux seguía mirando el flujo con
`observe_for`: no ataba el candidato a cada panel, no leía el freeze ni el acuse
del `.harpe` y `P` componía el prompt con el cwd del mux. Un delegado podía
mostrar el candidato de otro worktree o pedir un acuse que no le correspondía.

O3b cierra ese hueco en el cockpit. El candidato ahora se deriva por panel, el
acuse se lee del proyecto y la copia contextual de `y` permite llevar el freeze o
el acuse al portapapeles sin ejecutar nada. No es O4: el routing proporcional
sigue pendiente.

## Decisión

1. **`PanelReview` cachea por repo.** Cada panel tiene su `ReviewStatus` en un
   `HashMap<PathBuf, (Instant, ReviewStatus)>` y se refresca cada
   `REVIEW_REFRESH` (5 s). Con `enabled=false` devuelve `Off` sin tocar git; el
   mux no paga un diff por cada tick de un segundo.
2. **Repo por panel.** `panel_repo(info, mux_cwd)` elige `worktree`, después
   `repo` y por último el cwd del mux; sin sesión devuelve `None`. `steps_for`
   sólo ata el candidato del tab activo: usa `review_on =
   plan.review_required`, el repo del panel, el candidato de `Ready(view)` y el
   acuse del `.harpe`. Los tabs ocultos quedan con `review_on=false`, sin
   candidato ni acuse; una sesión `alive:false` conserva el último paso.
3. **Los artefactos son del proyecto.** Freeze, acuse y recibos viven en el
   `.harpe` del proyecto, no en el worktree. Para un delegado se corre
   `review freeze` y `review ack` desde la raíz del proyecto con
   `--repo <worktree>` (o con `--dir <proyecto>/.harpe`); el worktree sólo aporta
   los bytes que se hashean. Un `.harpe` local del worktree no lo ve el mux.
4. **`bind_receipt` ata el recibo al candidato.** Cuando el `.harpe` tiene
   recibos de varios worktrees, se usa el recibo de ese candidato; el más nuevo
   de otro diff no cuenta como evidencia del actual y cae en `evidence-stale`.
5. **`e` muestra el candidato del panel.** La línea es
   `candidato: <hash8> · revisión: <nivel> · lentes: N · acuse: <estado>` a 76
   celdas o más si cabe. Con 60–75 celdas de línea omite `lentes`; por debajo de
   60 deja
   `candidato: <hash8> · acuse: <estado>`; por debajo de 36 recorta el hash con
   `…` y, como último recurso, quita el prefijo `candidato:`. `acuse` y su estado
   (`pendiente`, `ok`, `sin congelar`, `no aplica`) nunca se recortan. Los casos
   sin freeze, `off` y `sin candidato` tienen su propia línea.
6. **`y` copia el siguiente comando, no lo ejecuta.** Con candidato y sin freeze
   copia `harpe review freeze --approve` y avisa `copiado: congelar <hash8>`; con
   freeze y sin acuse copia
   `harpe review ack --candidate <hash> --approve` y avisa
   `copiado: acuse <hash8>`; en cualquier otro caso copia el bloque del paso y
   avisa `copiado: paso de <label>`. El mux sólo lee y escribe el portapapeles.
7. **`P` usa el repo del panel.** `pane_prompt` deriva el candidato y las
   anotaciones del worktree del panel, no de `current_dir()`. Así un delegado
   compone su propio candidato y deja de mezclar el del mux.

## Alcance

- Sin teclas nuevas, sin dependencias, sin daemon ni protocolo. `e`, `y` y `P`
  cambian de contenido, no de contrato de teclas.
- El mux sólo lee: no crea freeze, no escribe acuse, no commitea, no pushea, no
  corre checks y no llama a un modelo.
- El candidato y el acuse se resuelven por panel del tab activo; los tabs ocultos
  no exigen acuse hasta activarse. Una sesión cerrada mantiene su último paso.
- Los artefactos se leen del `.harpe` del proyecto; el `.harpe` de un worktree no
  se consulta. La creación sigue siendo de la CLI con `--approve`.
- O3 queda cerrado con O3a (CLI) y O3b (cockpit). O4 sigue fuera de esta pieza.

## Tests y verificación (Windows, 2026-12-04)

- `rdd_view` 4/4: worktrees hermanos muestran y exigen su propio candidato, un
  tab oculto no pide acuse, `P` usa el candidato del worktree y un acuse de CLI
  pasa el panel de pendiente a `ok`.
- `rdd` 6/6, `flow` 4/4, la lib de `harpe-tui` pasa a 215/215 y `verify-all` a
  **144/144**. `fmt`, clippy `-D warnings` y build release quedan limpios.
- PTY real: A `8c5b5ceb…` y B `2cef51cb…` con acuses independientes; acusar A
  deja A en `entregar`/`ok` y B en `acusar`/`pendiente`. Un tab oculto no exige
  acuse. `P` en B muestra `candidato 2cef51` y en A `8c5b5c`.
- `minimo` muestra `revisión: off`/`no aplica`. Las líneas entran a 62/60/80/120;
  a 50 se corrigió el borde. El hash de `.harpe` no cambia al abrir, mover o
  copiar.

## Consecuencias

- Cada panel exige el acuse de su propio diff; un acuse de A ya no cubre a B y un
  recibo de otro worktree no se acepta como evidencia.
- `e` deja de ser sólo estado y paso: muestra candidato, nivel, lentes y acuse, y
  `y` convierte la vista en el siguiente comando sin ejecutarlo.
- `P` compone con el worktree correcto, así que el prompt de un delegado deja de
  arrastrar el candidato del mux.
- O3 cierra con CLI y cockpit; O4 puede usar el candidato y el nivel como insumo
  del routing proporcional, pero no se adelanta aquí.

## Límites

- **Es una foto por tick.** El candidato y el acuse del panel se refrescan cada
  5 s; un cambio reciente puede tardar hasta ese intervalo, y `r` reconstruye la
  vista pero no fuerza git fuera de `REVIEW_REFRESH`.
- **Los tabs ocultos no exigen acuse.** Recién al activarse se ata el candidato y
  aparece `acusar`; mientras están ocultos no bloquean `listo`.
- **El `.harpe` del worktree no se ve.** Los artefactos deben estar en el
  proyecto; un freeze local del worktree queda invisible aunque el hash coincida.
- **El acuse sigue siendo una declaración local.** `human: true` no es firma,
  identidad ni prueba de que alguien revisó el diff.
- **El mux no escribe.** No congela, no acusa, no commitea, no pushea, no corre
  checks ni llama a un modelo; `y` sólo copia.
- **La línea mínima prioriza `acuse`.** En anchos extremos conserva `acuse` y su
  estado aunque el render tenga que recortar el resto; no es una línea pensada
  para terminales muy angostas.
- **O4 no está incluido.** El routing proporcional por tamaño/riesgo sigue siendo
  una pieza aparte y no se documenta como hecha.
