# 0188 — Verificación visible: el recibo de checks en la home

Fecha: 2026-12-09
Estado: propuesta (diseño; sin implementar)

## Contexto

El cockpit ya muestra el cambio (0187) y el paso del flujo, pero **no muestra el recibo de checks**: cuando el workflow dice `failed_receipt` o `verificar`, el humano sólo ve la regla y el siguiente paso. Para saber *qué check falló y por qué* tiene que salir a una terminal y correr `harpe receipts show`. El recibo es la prueba de la verificación, y es justo la pieza que la home no enseña.

Medido antes de elegir, en esta máquina (Windows, release, índice y caché tibios), con un banco sintético fuera del repo: **200 recibos de 22 KB** cada uno (5 checks × 4.000 caracteres de salida, el peor caso del formato actual) = **4,4 MB**:

- `ReceiptStore::list()` (lee y parsea los 200): **109 ms**.
- Escanear el directorio + `metadata` de los 200 + parsear los 5 más nuevos: **73 ms**; el parseo de 5 es ~1 ms, el costo es el escaneo/`metadata` de Windows.
- Un recibo real suele ser menor (la salida está acotada a 4.000 caracteres por check); 22 KB es el techo con 5 checks.

Dos consecuencias que mandan la forma:

1. **El detalle no va al poll.** Un recibo puede pesar decenas de KB; el listado y el detalle van bajo demanda, como el diff de 0187.
2. **El poll ya lee todos los recibos.** `observe_with_status` (llamado en cada `/api/state`) hace `ReceiptStore::list()`, y `bind_receipt` lo repite por sesión con candidato: a 200 recibos son ~109 ms por llamada. Esta pieza **no lo empeora** (no agrega lectura al poll), pero deja el límite escrito: acotar esa lectura es una pieza aparte.

Por qué esta pieza y no otras:

- **Crear tareas desde la web**: es una comodidad de escritura; el spec de una tarea lo suele escribir el agente o el CLI, y la home ya lista y enlaza tareas (0183). El recibo, en cambio, es la mitad que falta del circuito de verificación.
- **Firma / auto-update / soak / auditoría**: siguen fuera por lo mismo que en 0187 (certificado, riesgo de cadena de suministro, puertas de release).
- **Búsqueda entre paneles, cola/difusión, anotaciones, restaurar sesiones**: ya descartadas por alcance, riesgo o falta de RPC; no cambiaron.

## Decisión

### 1. `GET /api/receipts` (lista, sólo lectura, bajo demanda)

```json
{
  "schema": "harpe-receipts/v1",
  "receipts": [
    { "id": "2026-12-09-abcdef123456-1a2b3c4d", "date": "2026-12-09",
      "candidate": "<sha256 completo>", "verdict": "fallo", "passed": 4, "failed": 1,
      "checks": 5, "age_ms": 183000 }
  ],
  "truncated": false,
  "skipped": 0,
  "error": null
}
```

- Lee `<dir>/receipts` (el `.harpe` del `serve`), ordena por **mtime** y devuelve los **5 más nuevos** (`MAX_ROWS`), con `truncated` si hay más.
- Para no `stat`ear miles de archivos, se agrupa por la **fecha del nombre** (`YYYY-MM-DD-`) y se escanean los días más nuevos hasta `MAX_SCAN = 200`, incluyendo el día más nuevo completo si lo supera; el orden dentro del día se decide por mtime. Un archivo ilegible o con JSON roto se **omite y se cuenta** en `skipped`; el resto se lista.
- `candidate` va completo (64 hex): la página lo compara con `flow.candidate` de la sesión activa para marcar `vigente` o `de otro candidato`. El estado ya publica ese hash (0181), así que no agrega exposición.
- `verdict` se acota (sin controles, ≤ 20), `age_ms` sale del mtime (`null` si no se puede leer), `checks` es el conteo.
- Sin `id` de sesión: el recibo es del proyecto del `serve`, igual que el flujo actual. Si el daemon está caído, los recibos se ven igual (son archivos), como las tareas de 0183.

### 2. `GET /api/receipts/<id>` (detalle, sólo lectura)

```json
{
  "schema": "harpe-receipt/v1",
  "receipt": {
    "id": "…", "date": "…", "candidate": "<sha256>", "verdict": "fallo",
    "passed": 4, "failed": 1,
    "checks": [
      { "name": "tests", "command": ["cargo", "test"], "ok": false, "exit_code": 1,
        "duration_ms": 1200, "findings": ["error[E0308]: …"],
        "output": "…" }
    ]
  },
  "truncated": false
}
```

- Se resuelve con `ReceiptStore::get(id)` (valida `[A-Za-z0-9_-]{1,128}`; nada de rutas, `..` ni barras). Id inválido o archivo ausente → **404**; el resto de errores de lectura → 404 también, con detalle acotado.
- Topes: `MAX_CHECKS = 20`, salida de cada check ≤ **4.000** caracteres (el mismo tope del recibo), `findings` ≤ 20 × 200, respuesta ≤ **96 KB**; lo que se corta deja `truncated: true` y un aviso. `command` se acota a 8 argumentos × 120 caracteres.
- La salida de un check puede traer rutas o texto del comando; es la misma exposición que el archivo del recibo, `harpe receipts show` y `/api/file`: token, sin HTML (la página usa `textContent`).

### 3. Caché

`receipts::Cache { at, rows }` con `REFRESH = 5 s` en `App` con **mutex propio** (como git y patches): un listado lento no bloquea `/api/state`. El detalle no se cachea (un archivo, lectura barata).

### 4. UI: bloque `verificación`

- Nuevo bloque `#receipts-block` en la columna derecha, después de `diff`: lista de hasta 5 filas `veredicto · passed/failed · hace Nm · <candidate8>`; la fila cuyo `candidate` coincide con el `flow.candidate` de la sesión activa se marca **vigente**; si no coincide, `de otro candidato`; sin candidato, `sin candidato`. `sin recibos` cuando la lista está vacía, y un `recargar` que vuelve a pedir.
- Clic en una fila → overlay `#receipt-view` (reusa `.modal`/`.modal-box`): por check, `ok/fallo · nombre · exit · duración`, `command`, `findings` y la salida en `<pre>` con scroll; `truncated` avisado. `Esc`, el botón o el fondo lo cierran (se suma al `keydown` de `Escape` existente).
- Se pide al cargar la página (una vez) y al `recargar`; **no** en el poll de 5 s. Al cambiar de sesión no se vuelve a pedir: sólo se recalcula la marca `vigente` con la lista ya cargada.
- El poll no debe tocar el overlay (no lo toca: sólo se re-renderiza el bloque cuando llega una lista nueva). A 390 px el bloque y el overlay caben, la salida scrollea dentro del modal y la página no gana scroll horizontal.
- En móvil vive en la pestaña `evidencia` (la columna derecha); hay que sumar el bloque a las listas de bloques que se ocultan en `bandeja` y `tareas`.

## Tests

Unitarios (`serve/receipts.rs`, nuevo módulo de la lib de `harpe-tui`, +5):
1. `list`: 7 archivos con mtimes distintos → 5 más nuevos, orden correcto, `truncated`; nombres que no son `.json` ignorados.
2. Un archivo con JSON roto se omite y suma `skipped`; los demás se listan; un directorio ausente da lista vacía sin error.
3. Resumen: `verdict` sin controles y ≤ 20, `age_ms` desde mtime y `null` si no se puede, `checks` = longitud.
4. Detalle: 20 checks máximo, salida ≤ 4.000, `findings` ≤ 20 × 200, respuesta ≤ 96 KB con `truncated`; `command` acotado.
5. Ids: válidos `[A-Za-z0-9_-]{1,128}`; `../x`, `a/b`, vacío y > 128 → rechazados sin tocar el disco; un id válido ausente → error de lectura.

HTTP (`tests/serve.rs`, +3):
6. `GET /api/receipts` sin token → 401; con token → 200, `harpe-receipts/v1`, la fila del recibo temporal con `fallo`/4/1 y `age_ms`; el cuerpo no contiene la ruta absoluta del temporal ni el token; `POST` → 405.
7. `GET /api/receipts/<id>` → 200 con el check que falla y su salida; id inexistente y `../x` → 404; un recibo sin checks → 200 `checks: []` con `verdict: "sin checks"`.
8. `/api/state` sigue en 200 y sin clave de recibos después de las llamadas; un `.harpe` sin `receipts/` da `receipts: []` (vacío honesto, no error).

UI (`tests/home_ui.rs`, +3):
9. Dos recibos escritos en `.harpe/receipts` (uno `ok`, uno `fallo`): el bloque muestra `fallo · 4/5` con la edad; el que coincide con el `flow.candidate` de la sesión activa dice `vigente` y el otro `de otro candidato`.
10. Clic en la fila → overlay con el check fallido, su `exit` y la salida; `Esc` cierra; tras esperar más de un ciclo de 5 s el overlay sigue abierto (el poll no lo borra).
11. A 390 px el bloque y el overlay no producen scroll horizontal de página y la salida scrollea dentro; un `.harpe` sin recibos muestra `sin recibos` y ningún botón.

Targets: **159 hoy → 159**. Módulo nuevo en la lib y tests en `serve.rs`/`home_ui.rs`; no hay archivo de test nuevo.

## Verificación manual (Windows, PTY real)

1. `cargo test -p harpe-tui --lib serve::receipts` + `cargo test -p harpe-tui --test serve --test home_ui` y `target/verify-all.ps1` en 159.
2. En un proyecto temporal, `harpe receipts check` con dos checks (uno pasa, uno falla): la home muestra `fallo · 1/2`, la edad y el candidato; al abrir, la salida del check que falla y su `exit`.
3. Cambiar el diff y volver a correr checks: el recibo anterior queda `de otro candidato` y el nuevo `vigente`; el flujo sigue mostrando `failed_receipt`/`verificar` como hoy.
4. `curl -H 'Authorization: Bearer t' /api/receipts` y `/api/receipts/<id>`: sin rutas absolutas, sin token, sin `../`; sin token 401; `POST` 405.
5. 200 recibos sintéticos: el listado responde en ~100 ms (el escaneo domina) y el detalle en pocos ms; el poll de `/api/state` no cambia respecto de antes de la pieza.
6. 390 y 720 px: bloque y overlay sin scroll horizontal; bandeja, diff y tareas de 0183/0187 sin regresiones.

## Alcance explícito

- **No se corren checks desde la web**: ejecutar `.harpe/checks.json` es una superficie de comandos arbitrarios y queda fuera, igual que lanzar el navegador (0164).
- Sin escritura ni borrado de recibos; sin re-ejecutar ni "reintentar" desde la UI.
- Sin historial más allá de 5 filas; sin paginación.
- Sin cambios en `/api/state`, `Flow`, daemon, protocolo, flags ni esquemas existentes.
- Sin tocar la lectura actual de recibos del poll (el límite medido queda anotado, no se arregla acá).
- Sin dependencias nuevas.

## Compatibilidad

- **Endpoints nuevos** `harpe-receipts/v1` y `harpe-receipt/v1`; `/api/state` no cambia (`harpe-web/v1` intacto) y ningún cliente viejo se rompe.
- El formato del recibo (`harpe-receipts`) no cambia: se lee el que ya escribe `harpe receipts check`.
- Sin daemon ni protocolo: los recibos son archivos, y se ven aunque el daemon esté caído.
- Sin flags: leer no requiere `--allow-*`; el guard y el token existentes cubren los dos endpoints. CSP intacta (sin `unsafe-inline`).
- Límite conocido: el recibo es del `.harpe` del `serve`, no del proyecto de cada sesión; es el mismo alcance que ya tiene el flujo (una pieza posterior puede resolverlo por proyecto).

## Consecuencias

- El circuito de revisión queda completo en la home: cambio (diff), verificación (recibo y salida de cada check) y decisión (congelar/acusar), sin salir a la CLI.
- El costo se paga al abrir: listado y detalle bajo demanda; el poll no suma lecturas.
- La salida de los checks se muestra con la misma exposición que el archivo del recibo y `/api/file`; token, sin HTML, con topes.
- Queda anotado un límite real medido: el poll ya lee todos los recibos y crece con ellos; acotarlo (o indexar) es una pieza de rendimiento aparte.
- Fuera, explícito: correr checks desde la web, borrar/reintentar, historial completo y flujo por proyecto.
