# 0151 — RDD: congelar y acusar

Fecha: 2026-12-04
Estado: implementado; verificado y commiteado en `d81f7c8` y `17eed10`

## Contexto

El motor de workflow miraba el recibo más nuevo sin atarlo al diff que se estaba
revisando. Así, un recibo `ok` de otro candidato podía marcar `listo`, o un fallo
viejo podía seguir bloqueando un cambio nuevo. Faltaba la pieza central de RDD:
congelar el candidato que se revisa, guardar el plan y exigir un acuse humano de
**ese** candidato antes de decir `listo`.

O3a cierra ese hueco en la CLI y en el motor. El cockpit todavía no exige el
acuse; O3b llevará el candidato por panel/worktree a `e`. Esta decisión cubre
sólo O3a y no adelanta O3b.

## Decisión

1. **Freeze.** `harpe review freeze --approve` congela la evaluación y el plan
   actuales en `.harpe/reviews/<candidate>.json`, schema
   `harpe-review-freeze/v1`, con `candidate` (SHA-256), `level`, `lenses`
   (nombre y foco), `checks`, `files`, `paths` y `date` (UTC). Sin `--approve`
   falla con `se requiere --approve para congelar; no se escribió nada`; con HEAD
   limpio o sólo rutas operativas falla con
   `HEAD limpio: no hay candidato que congelar`. Es content-addressed: congelar
   dos veces el mismo candidato escribe el mismo archivo (con backup) y otro diff
   es otro archivo. No corre los checks: sólo guarda el plan.
2. **Ack.** `harpe review ack --candidate <sha> --approve` escribe
   `.harpe/reviews/<candidate>.ack.json`, schema `harpe-review-ack/v1`, con
   `candidate`, `level`, `findings {count,high,medium,low}`, `note?`, `date` y
   `human: true`. Sin `--approve` no escribe. Exige que exista el freeze y que el
   candidato actual coincida; si cambió, falla con
   `el candidato cambió: congelá y revisá de nuevo`. El `candidate` interno se
   valida contra el nombre del archivo, así que copiar un acuse a otro hash no
   vale. `--findings` es `count,high,medium,low` (los campos faltantes se
   completan con 0); sin él, todo queda en 0. La nota es opcional, máxima de 200
   caracteres, y se rechaza si parece un secreto. El nivel del acuse se copia del
   freeze.
3. **`.harpe` nunca es candidato.** `candidate_paths` descarta siempre `.harpe/`,
   `.harpe-delegation.md` y `.harpe-annotations.md`, también cuando se pasan por
   `--path`, sin depender de `.gitignore`. Así un freeze no se convierte en el
   candidato siguiente. El resto de `hash_paths` y el formato del hash no cambian.
4. **Binding de evidencia.** `WorkflowInputs` suma `review_on`,
   `current_candidate`, `receipt_candidate` y `ack`. El orden declarado es
   `permission` > `decision_pending` > `failed_receipt` > `evidence-stale` >
   `evidence-missing` > `ack-required` > `ready` > `verifying` > `working`.
   - `failed_receipt` sólo aplica al candidato actual; un fallo de otro diff cae
     en `evidence-stale` y deja el estado en `verificando`.
   - Sin recibo para el candidato actual, `evidence-missing` deja `verificando`.
   - Un recibo `ok` del candidato actual, sin tareas abiertas y sin acuse, da
     `ack-required` → `necesita decisión`, con el paso `acusar` y el comando
     `harpe review ack --candidate <hash> --approve`.
   - Con el acuse, la regla `ready` da `listo`. `listo` exige acuse también en el
     nivel pasivo: el nivel decide cómo se revisa, no si una persona acepta.
   - `review_on=false` conserva el comportamiento anterior; con recibo `ok` y sin
     tareas puede dar `listo`. En la práctica `minimo` también apaga recibos, así
     que queda `trabajando`. No es un bug: no hay perfil con review off y recibos
     on.
5. **O3a es CLI, no cockpit.** Los comandos `workflow state`, `next` y `handoff`
   usan `observe_rdd`; el mux sigue con `observe_for`, así que
   `current_candidate = None` y todavía no exige acuse. O3b hará el candidato por
   panel/worktree en `e` y corregirá `compose_prompt`, que hoy usa el cwd del mux
   para un delegado.
6. **Sólo lectura y escritura explícita.** Freeze y ack no commitean, no pushean,
   no corren checks automáticos y no llaman a un modelo. Las escrituras pasan por
   el guard, dejan backup y se publican con `.tmp` + `rename`. El JSON contiene
   hashes, nivel, nombres de lentes, rutas, conteos y la nota acotada del acuse:
   nunca contenido de archivos ni texto de hallazgos.

## Alcance

- Nuevos comandos `harpe review freeze` y `harpe review ack`, con `--repo`,
  `--path`, `--config`, `--checks`/`--findings`, `--note` y `--approve` según
  corresponda. Nuevo módulo `harpe-review/src/rdd.rs` y binding en
  `harpe-workflow`.
- Sin teclas nuevas, sin cambios en el mux, sin daemon ni protocolo. No hay
  dependencias externas nuevas: sólo `harpe-guard` interno en `harpe-review`.
- Sin commit, push, checks automáticos ni modelo. El acuse no es una firma
  criptográfica ni una prueba de que alguien leyó el diff.
- `.harpe/` queda fuera del candidato incluso con `--path`; el candidato y su
  hash no cambian por escribir el freeze o el acuse.
- El estado RDD vive en la CLI; O3b es la pieza que lo lleva al cockpit.

## Tests y verificación (Windows, 2026-12-04)

- `harpe-review` 11/11, con 7 de `rdd`; `harpe-workflow` 13/13; `rdd` 6/6; la
  lib de `harpe-tui` pasa a 211/211 y `verify-all` a **143/143**. `fmt`, clippy
  `-D warnings` y build release quedan limpios.
- PTY real: el candidato A `46f945bd…` se congeló dos veces con el mismo archivo;
  con HEAD limpio no se congela nada; el acuse de A deja `listo`. El candidato B
  `9c807eb9…` da `evidence-stale`; un acuse copiado al nombre de B se ignora. El
  perfil `minimo` queda en `working`.
- `.harpe` presente o ausente dan el mismo candidato, y `receipts`, `review` y
  `delegate` coinciden en el hash.
- Sin red y sin modelo: ninguna prueba llama a un endpoint. El hash del árbol no
  cambia por leer el estado.

## Consecuencias

- Un recibo o un fallo de otro diff ya no decide el estado: la evidencia se ata
  al candidato actual y el acuse es el último paso antes de `listo`.
- Congelar y acusar deja un rastro local, content-addressed y reversible, sin
  commit ni push; el freeze y el acuse se pueden inspeccionar y borrar a mano.
- El acuse humano se vuelve obligatorio para `listo` en todos los niveles,
  incluido el pasivo, sin convertir el nivel en un permiso.
- O3a desbloquea O3b: el cockpit podrá mostrar el candidato por panel y pedir el
  acuse en el lugar donde ya se ve el paso.
- La CLI gana dos comandos con `--approve`; el mux no gana teclas ni exige nada
  todavía.

## Límites

- **El acuse no es una atestación.** `human: true` es una declaración local del
  archivo; no hay firma, identidad, sello de tiempo verificable ni prueba de que
  alguien revisó el diff.
- **El mux no exige acuse todavía.** Sólo `workflow state`/`next`/`handoff` usan
  el binding; `e` y el resto del mux siguen con `observe_for`. O3b es la pieza
  pendiente y también debe corregir `compose_prompt` para delegados.
- **`minimo` no ejercita el camino nuevo.** Review off y recibos off dejan
  `trabajando`; el caso legacy con recibo `ok` y sin tareas no se alcanza con los
  perfiles actuales.
- **El freeze no verifica el plan.** Guarda nivel, lentes y checks calculados; no
  ejecuta los checks ni comprueba que el modelo o el revisor existan.
- **Los conteos son declarados.** `findings` no se contrasta con anotaciones ni
  con el contenido del diff; es lo que la persona escribe.
- **No hay hash corto.** El candidato debe ser un SHA-256 completo de 64 hex; un
  prefijo se rechaza como `candidato inválido`.
- **La nota es texto plano.** Se filtra por secretos y se acota a 200 caracteres,
  pero no se cifra ni se puede editar sin reescribir el acuse.
- **`.harpe` no se puede revisar ni con `--path`.** La exclusión es deliberada;
  si una pieza futura necesita revisar esos archivos, requiere otra decisión.

- **Los artefactos RDD son del proyecto.** Para un panel delegado, `review freeze` y `review ack` se corren desde la raíz del proyecto con `--repo <worktree>` (o con `--dir <proyecto>/.harpe`). El worktree sólo aporta el repo que se hashea; freeze, acuse y recibos viven en el `.harpe` del proyecto que lee el mux. Un `.harpe` local del worktree no lo ve el cockpit.
