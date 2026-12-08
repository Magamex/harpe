# 0180 — Acuse RDD desde la home

Fecha: 2026-12-08
Estado: propuesta (diseño; sin implementar)

## Contexto

0179 dejó la bandeja con el motivo `acuse` y un botón que copia `harpe review ack --candidate <sha> --approve`. El circuito sigue terminando en la CLI.

Lo bueno es que **el motor ya tiene todo lo que hace falta**: `harpe_review::rdd::ack` valida que el candidato sea el actual (recalcula y compara), exige que exista el congelado, filtra la nota por secretos, y escribe con `require_safe` + `backup` + `tmp`/`rename` en `.harpe/reviews/<candidate>.ack.json`. La web no necesita escribir nada por su cuenta: necesita **una puerta HTTP a esa función**.

Dos límites del artefacto hay que decir antes. Uno: el acuse no lleva conteo de hallazgos cuando no se pasa `--findings`; la web tampoco los pide, así que graba ceros **igual que la CLI sin `--findings`**, y eso se muestra al usuario. Dos: el JSON no distingue el canal (web o CLI) porque `Ack` tiene `deny_unknown_fields` y agregar un campo rompería `read_ack` de la CLI; el acuse es un acto humano, no un log.

## Decisión

### 1. `POST /api/review/ack`, cuerpo mínimo

```json
{ "session": "3f9a1c02-…", "candidate": "8f2a…64" }
```

- `session` obligatorio; `candidate` opcional pero, si viene, tiene que ser el actual.
- Cuerpo ≤4 KB, `application/json`, sólo POST, `Origin` y token como el resto.
- El server resuelve **todo** lo demás: repo del panel (`worktree` del delegado o cwd del mux), `dir` = `.harpe` del proyecto, `paths` = `candidate_paths(repo)` filtrados por `.harpe*`, `config` = `ReviewConfig::load(dir)`.
- Errores: 400 body; 401 token; 403 sin `--allow-write`; 404 sesión desconocida o sin candidato; 409 candidato distinto del actual o sin congelado; 200 `{ "candidate", "level", "date", "already" }`.
- Nunca acepta `repo`, `paths`, `note` ni `findings` del cliente: el cuerpo es cerrado y las claves desconocidas son 400.

### 2. Flag: `--allow-write`, sin flag nuevo

El acuse escribe un artefacto del proyecto en `.harpe/`, exactamente la capacidad que `--allow-write` ya habilita para `/config`. Un `--allow-ack` sería un segundo flag para la misma capacidad y una invitación a habilitar los dos por comodidad. Costo de reusar: quien habilita configuración también habilita acuses; se mitiga con que el acuse exige candidato actual, congelado y un clic de confirmación.

Se actualiza el texto de arranque y la ayuda de `--allow-write` a «escribir configuración y acuses en `.harpe/`» (hoy dice «7 archivos»). `/config` no cambia de comportamiento.

### 3. Binding: lo hace `rdd::ack`, no el endpoint

El endpoint no confía en el hash que manda la página: calcula el actual con `assess` y, si el `candidate` del cuerpo difiere, responde 409 **antes** de llamar a `ack`. Después `ack` vuelve a comprobar (recalcula y compara) y exige el congelado; si el diff cambió entre la comprobación y la escritura, la función falla y no escribe. Doble red, misma fuente.

- Sin candidato (HEAD limpio): 404 `HEAD limpio: no hay candidato que acusar`.
- Sin congelado: 409 `no hay congelado para ese candidato` (mismo texto que la CLI).
- Candidato viejo: 409 `el candidato cambió: congelá y revisá de nuevo`.

### 4. Idempotencia

Antes de escribir, `read_ack(dir, candidate)`; si ya hay acuse, responde 200 con `already: true` y **no** reescribe. Un doble clic no duplica ni cambia la fecha. Si dos requests llegan a la vez, ambos escriben el mismo archivo con el mismo contenido de forma atómica; el último gana y el resultado es el mismo.

### 5. Conteo de hallazgos: ceros, y se dice

El `Ack` exige `findings`; la web no pregunta conteos, así que usa `FindingsCount::default()` (cero), que es exactamente lo que graba `harpe review ack` cuando se omite `--findings`. La UI lo dice en el diálogo: `acuse sin conteo de hallazgos (como ack sin --findings)`. Quien quiera conteos usa la CLI; no se inventan números.

### 6. UI

- En una fila `acuse`: botón `acusar` junto a `copiar acuse`.
- Deshabilitado si `caps.write` es falso, con `title="requiere --allow-write"`.
- Al hacer clic: `confirm("¿acusar el candidato 8f2a1c02?")` → POST → `acuse registrado` y la fila desaparece en el siguiente poll (o se refresca de inmediato).
- Errores: 403 → `requiere --allow-write`; 409 → `el candidato cambió: congelá y revisá de nuevo` y la fila se queda; 404 → `sin candidato`; cualquier otro, el mensaje acotado del server.
- `copiar acuse` se mantiene: sirve para la CLI y para dejar constancia del comando.

### 7. Nada más

Sin acuse masivo, sin aprobar cambios de código, sin merge, sin tocar `/config`, `bots.json`, esquemas, daemon ni protocolo. Sin dependencias nuevas. Sin escritura sin flag.

## Alcance explícito

- Un endpoint y una acción de UI; no hay acuse por lote ni por candidato elegido a mano.
- No se agrega `source`/`channel` al JSON del acuse: el artefacto queda idéntico al de la CLI.
- No se piden conteos de hallazgos ni nota desde la web (la nota de la CLI sigue existiendo).
- Sin cambios en el motor (`rdd.rs`), en el binding de 0179 ni en la bandeja.
- Sin nuevo flag; `--allow-write` amplía su texto, no su alcance real (ya escribía en `.harpe`).
- Sin notificaciones, sin historial de acuses en la web (el archivo es el historial).

## Tests

Unitarios (`serve/home.rs` o `serve/review.rs`, lib de `harpe-tui`, +4):
1. Parseo del cuerpo: `session` obligatorio, `candidate` opcional de 64 hex, `repo`/`paths`/`findings`/`note` y `kind` desconocidos → 400.
2. `acks_for`: sesión ausente → 404; sesión sin repo → 404; sesión con repo sin candidato (HEAD limpio) → 404.
3. Binding: candidato del cuerpo distinto del actual → 409 sin llamar a `ack`; candidato igual → sigue.
4. `--allow-write` falso → 403 antes de tocar el disco.

Integración (`tests/serve.rs`, mismo target, +4), con daemon, repo git temporal y `--allow-write`:
5. `harpe review freeze --approve` y luego `POST /api/review/ack` con el candidato actual → 200 y existe `.harpe/reviews/<candidate>.ack.json`; segundo POST → 200 `already: true` y el archivo no cambia (hash igual).
6. Candidato viejo en el body → 409 y no se crea ningún `.ack.json`.
7. Sin `--allow-write` → 403 y el repo queda byte-idéntico (hash antes/después).
8. Delegado: `POST` con su `session` usa el worktree para el candidato y el `.harpe` del proyecto para el artefacto; sin token de panel no hace falta (no adjunta, sólo escribe).

UI (`tests/home_ui.rs`, mismo target, +3):
9. Fila `acuse` con `acusar` habilitado con `--allow-write` y deshabilitado sin él.
10. Clic + confirmación → la fila desaparece tras el poll y aparece `acuse registrado`.
11. 409 simulado (cambiar el diff entre la carga y el clic) → la fila se queda y el mensaje es el de candidato cambiado.

Targets: **159 hoy → 159**. No hace falta archivo nuevo; los unitarios van al lib y el resto a `serve.rs` y `home_ui`.

## Verificación (Windows, PTY real)

1. `cargo test -p harpe-tui --test serve --test home_ui` y `target/verify-all.ps1` en 159.
2. `harpe serve --token t --allow-write --allow-start --allow-input`; panel con RDD en `acuse`; la fila muestra `acusar`; el clic pide confirmación, responde `acuse registrado` y la fila desaparece.
3. El artefacto existe en `.harpe/reviews/<candidate>.ack.json`, con el mismo formato que el de la CLI (`diff` de dos archivos de acuse, uno por cada vía).
4. Segundo clic (si se recarga y la fila sigue): `already`, sin cambios en el archivo.
5. Cambiar el diff y recargar: el paso vuelve a `verificar` y no hay acuse nuevo; un POST con el hash viejo da 409.
6. Sin `--allow-write`: `acusar` deshabilitado y el POST 403; `git status` del repo sin cambios.
7. Delegado: el acuse se escribe en el `.harpe` del proyecto, no en el worktree.

## Consecuencias

- El ciclo RDD se cierra en la home: revisar, acusar y ver el paso cambiar sin abrir la CLI.
- No se duplica la lógica ni la escritura: la web es una puerta a `rdd::ack`, con su guard, backup, binding y filtro de secretos.
- El costo es una capacidad más en `--allow-write`, explícita en la ayuda; no un flag nuevo.
- El acuse de la web queda con conteo cero de hallazgos, igual que la CLI sin `--findings`; se dice en el diálogo para que nadie lo lea como «sin hallazgos».
- El artefacto no registra el canal: web y CLI producen archivos idénticos. Si el dueño quiere procedencia, es una decisión aparte con su propio campo y su migración.
- Queda fuera, explícito: acuse por lote, aprobar código, merge y nota desde la web.
