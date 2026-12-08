# 0181 — Congelar el candidato desde la home

Fecha: 2026-12-08
Estado: propuesta (diseño; sin implementar)

## Contexto

0180 abrió el acuse desde la home, pero el paso anterior —congelar— sigue siendo sólo de la CLI. La bandeja muestra `acuse`, el botón `acusar` responde 409 `no hay congelado para ese candidato`, y el circuito no se puede cerrar sin abrir una terminal.

El motor existe y hace lo pesado: `harpe_review::rdd::freeze(dir, request, approve)` recalcula el candidato con `assess`, arma nivel, lentes, checks y paths con `plan`, y escribe con `require_safe` + `backup` + `tmp`/`rename` en `.harpe/reviews/<candidate>.json`. Igual que con el acuse, la web necesita una puerta, no una reimplementación.

Dos detalles del motor condicionan el diseño. `freeze` **no** acepta un candidato esperado: calcula el suyo y escribe. Y `read_freeze` valida hash y schema, así que sirve para idempotencia y para saber si hay congelado.

## Decisión

### 1. `POST /api/review/freeze`, cuerpo cerrado

```json
{ "session": "3f9a1c02-…", "candidate": "8f2a…64" }
```

- `session` obligatorio; `candidate` opcional, y si viene tiene que ser el actual.
- 4 KB, `application/json`, sólo POST, `Origin` y token como el resto; `--allow-write` para escribir.
- El server resuelve repo (worktree o cwd), `dir` (`.harpe` del proyecto), `paths` (`candidate_paths(repo)` filtrados por `.harpe*`), `config` (`ReviewConfig::load(dir)`) y `checks` (`dir/checks.json` si existe; vacío si no). **No** acepta `repo`, `paths`, `checks`, `config` ni `findings` del cliente.
- Respuestas: 200 `{ candidate, level, lenses, files, date, already }`; 400 cuerpo; 401 token; 403 sin `--allow-write`; 404 sesión desconocida o sin candidato (`HEAD limpio: no hay candidato que congelar`); 409 candidato distinto del actual.

### 2. El clic es la aprobación; no hay campo `approve`

La CLI exige `--approve` porque una escritura por línea de comandos debe ser deliberada. En la web la deliberación es el **clic con confirmación**, y el endpoint ya está detrás de token, `Origin`, `--allow-write` y un cuerpo cerrado. Un campo `approve: true` no agregaría seguridad: cualquier script con token y flag puede mandarlo igual. Se llama a `freeze` con `approve = true` porque el server ya verificó las tres puertas; es la misma decisión que 0178 tomó para cerrar una sesión y 0180 para acusar.

### 3. `freeze_at`: cerrar la carrera entre comprobar y escribir

El endpoint calcula el candidato para el 409 y después `freeze` vuelve a calcularlo: si el diff cambia en el medio, `freeze` escribiría **otro** candidato, uno que la persona no confirmó. Silencioso y evitable.

Se agrega al motor:

```rust
pub fn freeze_at(dir: &Path, request: &FreezeRequest, expected: &str, approve: bool) -> Result<Freeze>;
```

Calcula el plan, compara con `expected` y sólo entonces escribe; si no coincide, `el candidato cambió: recargá y congelá de nuevo` y **nada** se escribe. `freeze` queda como el caso sin candidato esperado (calcula y escribe); el CLI no cambia de comportamiento. La web usa `freeze_at`.

### 4. Idempotencia

Antes de escribir, `read_freeze(dir, candidate)`; si ya hay congelado, 200 con `already: true` y el congelado existente, **sin reescribir** (se conserva la fecha y el nivel originales, vengan de la CLI o de la web). Congelar dos veces el mismo candidato no falla ni duplica: el nombre es el hash.

### 5. Estado entre congelar y acusar

`Flow` suma `frozen: bool` (aditivo), calculado con `read_freeze(dir, candidate).is_ok()`. La fila `acuse` muestra:

- `congelar` si `!frozen` (con el nivel que ya trae `routing` en el estado, si está);
- `acusar` si `frozen`.

El paso del workflow no cambia: sigue en `ack-required` hasta el acuse, porque el congelado no es una aceptación. No se toca el schema del workflow ni la bandeja.

### 6. Dos botones, no un flujo «congelar y acusar»

Congelar define **qué** se revisa (nivel, lentes, checks, paths); acusar es **aceptarlo**. Un solo clic que hiciera las dos cosas juntaría dos decisiones distintas y dos escrituras: si el acuse falla después del congelado, queda un congelado sin acuse y el usuario no sabe si el clic «contó». El costo de dos botones es un clic más; el beneficio es que cada artefacto corresponde a una decisión.

## Alcance explícito

- Un endpoint y un botón; sin lote, sin congelar varios paneles a la vez.
- Sin aprobar código, merge ni firma; el congelado no autoriza nada.
- Sin cambios en `/config`, `bots.json`, workflow, esquemas del acuse ni daemon/protocolo.
- Sin dependencias nuevas.
- Sin escritura sin `--allow-write`.
- El texto de arranque de `--allow-write` pasa a «configuración, congelados y acuses» (ya se amplió en 0180 a «configuración y acuses»).

## Tests

Unitarios (`serve/review.rs` + `harpe-review` lib, +4):
1. Cuerpo: `session` obligatorio, `candidate` opcional de 64 hex, claves desconocidas (`repo`, `paths`, `checks`) → 400.
2. `freeze_at`: candidato esperado distinto del calculado → error y **no** escribe; igual → escribe.
3. `read_freeze` posterior valida el archivo; un congelado copiado a otro hash se rechaza (ya cubierto por el motor, se reusa).
4. `frozen` en `Flow`: verdadero con congelado, falso sin él, falso con revisión off.

Integración (`tests/serve.rs`, +4), repo git temporal con daemon y `--allow-write`:
5. `POST /api/review/freeze` con el candidato actual → 200 y `.harpe/reviews/<candidate>.json`; el JSON del endpoint y el de `harpe review freeze --approve` en el mismo repo son **idénticos byte a byte** (misma fecha; el test corre en la misma corrida).
6. Segundo POST → 200 `already: true`; el archivo no cambia (hash y fecha iguales).
7. Candidato viejo en el cuerpo → 409 y ningún archivo nuevo; sin `--allow-write` → 403 y el repo intacto.
8. Flujo completo: freeze por HTTP → `POST /api/review/ack` (0180) → 200; el paso deja de ser `ack-required` en el siguiente `/api/state`.

UI (`tests/home_ui.rs`, +3):
9. Fila `acuse` sin congelado muestra `congelar` y no `acusar`; tras congelar, al siguiente poll muestra `acusar`.
10. Confirmación con el candidato corto y, si hay routing, el nivel; aviso `congelado` y ningún error de consola.
11. 409 (cambiar el diff antes del clic) deja la fila con `el candidato cambió: recargá y congelá de nuevo`; sin `--allow-write`, el botón está deshabilitado.

Targets: **159 hoy → 159**. Sin archivo nuevo: unitarios al lib, HTTP a `serve.rs`, UI a `home_ui`.

## Verificación (Windows, PTY real)

1. `cargo test -p harpe-tui --test serve --test home_ui` y `target/verify-all.ps1` en 159.
2. `harpe serve --token t --allow-write --allow-start --allow-input`; panel con `ack-required` y sin congelado: la fila muestra `congelar`; el clic confirma, escribe `.harpe/reviews/<sha>.json` y la fila pasa a `acusar`.
3. Comparar ese archivo con el de `harpe review freeze --approve` en el mismo repo: mismo contenido.
4. Segundo clic en `congelar` (si se fuerza por HTTP): `already`, sin cambios.
5. Cambiar el diff y recargar: la fila vuelve a `congelar`; el POST con el hash viejo da 409.
6. Sin `--allow-write`: `congelar` deshabilitado y el POST 403; `git status` sin cambios.
7. Delegado: el congelado se escribe en el `.harpe` del proyecto, no en el worktree.

## Consecuencias

- El circuito RDD se cierra entero en la home: congelar, acusar y ver el paso cambiar, sin CLI.
- La web sigue siendo una puerta al motor: guard, backup, binding y formato son los mismos; lo único nuevo es `freeze_at`, que elimina una carrera real.
- El estado gana un booleano (`frozen`) y la bandeja dos botones; ni workflow ni schemas de artefactos cambian.
- Dos clics en vez de uno es deliberado: congelar y aceptar son decisiones distintas y cada una deja su archivo.
- Queda fuera, explícito: congelar en lote, congelar sin mirar el nivel, aprobar código o merge, y firmar.
