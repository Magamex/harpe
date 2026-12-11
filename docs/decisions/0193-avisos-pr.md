# 0193 — Avisos de cambios en el PR del proyecto

Fecha: 2026-12-11
Estado: implementado; commiteado en `f5d5445` + `3f94930`

Base: `8ce648a` (0.29.0).

## Contexto

La 0.29 dejó la cola de avisos en `assets/avisos.js`, con dependencias inyectadas
y un harness de Node. Esa cola sólo miraba la bandeja: filas que entran con
`age_ms === null`, un `Set` de vistas, pendientes, cooldown de 10 s y poda de lo
que sale. La home ya mostraba el PR y los checks del proyecto (0.28), pero un
check que pasa a fallar o una revisión que se rechaza sólo se veía mirando la
pantalla.

La tentación era una segunda cola para el PR. Se descartó: repetiría el `Set`, la
cola, la poda y el cooldown, y sobre todo dos cooldowns independientes sonarían
dos veces ante un cambio simultáneo. El switch, el permiso y el cooldown son uno
solo, así que la cola también.

## Decisión

1. **Generalizar `createAvisos`, no duplicarla.** El módulo acepta `keyOf(row)`,
   `textOf(row, rows)`, `edgeOf(row)`, `setTitle` opcional y un `cooldown`
   compartido. La bandeja usa `rowKey` y `age_ms === null` como borde; el PR usa
   una firma y considera borde todo cambio de firma. Dos instancias en `home.js`
   comparten `noticeCooldown = { at: Number.NEGATIVE_INFINITY }`, así que un
   flush de bandeja y uno de PR no suenan dentro de los mismos 10 s.
2. **Un aviso por flush, con los textos unidos.** `flush` arma una línea por
   firma nueva, las deduplica y las une con `\n`; el límite es el aviso, no la
   cola: si el texto pasa de 120 caracteres se corta con `…` y no queda nada
   pendiente por el recorte. Antes de 0.30 la bandeja ya combinaba motivos; esta
   vuelta lo mantiene (`bandeja · permiso, acuse`) en vez de una línea por fila.
3. **La firma incluye los conteos.** `prSignature` guarda `state`, `number`,
   `draft`, `review`, y de `checks`: `state`, `ok`, `fail`, `pending`, `skip`,
   `total` y `truncated`. El motivo es concreto: `checks.state` sigue en `ok`
   cuando los checks pasan de 3 a 5, y ese cambio también importa. La firma se
   serializa con `JSON.stringify` como clave de la cola.
4. **Los transitorios quedan fuera de la firma.** `PR_UNAVAILABLE` reúne
   `deadline`, `rate`, `sin gh`, `sin sesión`, `sin permiso`, `error`, `sin repo`
   y `sin remoto`. Esas filas no entran en la cola y no pisan la última firma
   conocida del proyecto; cuando vuelve `ok` con la misma firma, no se re-avisa.
   Sin esto, cada poll con `gh` lento produciría un aviso falso.
5. **`prime`: la primera lectura siembra sin avisar.** El primer `/api/github`
   sólo registra lo que hay. Con el gate apagado (`gated: true`) se borra el
   `primed`, así que la primera respuesta al encenderlo es una base nueva. Un
   proyecto que aparece por primera vez también se siembra solo (`baselines`):
   no se anuncia como si su PR hubiera cambiado.
6. **Un solo switch.** El botón `avisos` se movió a la cabecera de la home y
   sigue siendo opt-in; apagarlo llama `clearPending` en las dos colas. La
   preferencia sigue en `harpe.home.v1` y el permiso es el del navegador.

## Alcance

- Un aviso por cambio de PR: checks a `fallan` o de vuelta `ok`, cambio de
  conteo, revisión a cambios pedidos o aprobado, PR que aparece o se cierra, y
  otro número de PR.
- El texto es `<proyecto> · PR #n · <checks> · <review>` o
  `<proyecto> · sin PR`; `sin checks` cuando el PR no tiene rollup.
- Hasta ocho proyectos, el tope de `/api/github`; sin endpoints, flags ni
  esquemas nuevos.
- Fuera de alcance: checks individuales, comentarios, historial de PRs y
  cualquier escritura en GitHub.

## Tests y verificación (Windows, 2026-12-11)

- `node scripts/avisos-queue.mjs`: **28 casos**. Bandeja: dos bloqueos, dos
  motivos combinados, apagado, apagado y re-encendido, fila acusada, fila que
  sale y vuelve. PR: `prime`, conteo 3→5 con el mismo `checks ok` y la vuelta de
  fallar a `ok`, otro número y `sin PR` en los dos sentidos, transitorio sin
  pisar la firma, cooldown compartido, revisión, apagado con un cambio encolado,
  `sin remoto` sin falso "PR apareció" y recorte a 120 con puntos suspensivos.
- `--lib serve` 129; `--test serve` 63; `--test browser` 9; `--test home_ui` 45;
  `--test home_ops` 6; `--test serve_ws` 7; `--test inbox` 5; `--test inbox_age`
  3; `--test notify` 9; `--test decision_notices` 8; `verify-all` **159**.
  `fmt`, clippy `-D warnings` y `build --release` en 0.
- Prueba real del Tester: primera lectura sin avisos y el cambio sí; 3→5 `ok`
  avisa; `ok`↔`fallan`; revisión a cambios pedidos y aprobado; `sin PR`↔PR y PR
  nuevo; los ocho transitorios no avisan ni pisan la firma; en navegador con
  permiso, dos proyectos que cambian juntos dan una notificación de dos líneas y
  dos motivos de bandeja una combinada; apagar y reencender con un cambio
  encolado no suena; a 390 px el botón entra en la cabecera sin solapes y el
  título `(2) harpe · home` no cambia.
- Pasada real contra `cli/cli#15247`: esquema, 20 contextos con
  `truncated:true`, 1,0–1,2 s con `?refresh=1`, sin URL ni token; dos `GET` sin
  refresh comparten `generated_at`.

## Consecuencias

- El mismo aviso sirve para la bandeja y para el PR, con una sola cola, un solo
  switch y un solo cooldown: no pueden sonar dos veces por el mismo cambio.
- El harness cubre las dos variantes con el reloj falso, sin navegador ni
  permisos, y corre en `scripts/check.ps1` y en CI.
- Un cambio de PR se ve en la línea de la cabecera al ritmo de la caché y, si los
  avisos están encendidos, también como notificación.

## Límites

- **Latencia de hasta ~75 s.** La caché es de 60 s y el poll de GitHub corre cada
  tercer tick de 5 s; `r` fuerza `?refresh=1` y lo ve al instante.
- **Recorte de 120 caracteres.** Con nombres largos o tres o más proyectos, las
  líneas que no entran se cortan (la segunda puede quedar cortada dentro del
  nombre). Nombrar todos pediría un resumen tipo `y N más`, que no está en este
  slice.
- **La firma vive en la página.** Recargar la home pierde la última firma y la
  primera lectura vuelve a sembrar; no hay aviso de lo que cambió mientras la
  pestaña estaba cerrada.
- **Sin permiso no hay aviso.** La cola no suena y el botón lo dice; con el gate
  apagado tampoco hay avisos de PR.
- **Sólo el PR abierto más reciente**, sólo `github.com`, sólo lectura, y sin
  avisos de checks individuales ni de comentarios.
