# 0179 — Bandeja operativa en la home

Fecha: 2026-12-08
Estado: propuesta (diseño; sin implementar)

## Contexto

`/api/state` ya trae una bandeja (`inbox`) con motivos `permiso`, `error` y `cerrado`, edad desde que el server vio la condición, y la home ya la pinta en la columna derecha: `label · motivos`, seis filas, sin edad y sin forma de saltar.

Lo que falta para que sea operativa no es un endpoint nuevo: es (a) el motivo de RDD que hoy no aparece —un panel con el paso `ack-required`—, (b) la edad visible, (c) un salto a la pestaña correcta y (d) el comando de acuse exacto para copiar. Las acciones que escriben (acusar, marcar tarea) **no tienen RPC**: `review ack` y `tasks update` son CLI sobre archivos. No se inventan.

## Decisión

### 1. Sin endpoint nuevo: la misma bandeja, más útil

Se reusa `inbox` de `/api/state` (mismo poll de 5 s y las cachés de 5 s con deadline de 900 ms). El server agrega un motivo y un dato; la home pinta edad, salto y copia. Si el daemon no responde, `daemon.ok: false`, la bandeja queda vacía y la home muestra `daemon no responde`: no se reciclan filas viejas.

### 2. Cuarto motivo: `acuse`

En `state.rs::reasons_for`, si `session.flow.rule == "ack-required"` se agrega `acuse`. Deduplicado con los demás motivos; una sesión sigue siendo **una** fila.

Prioridad y orden: `permiso` → `error` → `acuse` → `cerrado`, y dentro de cada motivo el más viejo primero (edad descendente), con el id como desempate. Un bloqueo manda; un error es un agente parado; un acuse es trabajo listo esperando a una persona; cerrado es limpieza.

### 3. Edad honesta: también del `acuse`

Hoy `Ages` calcula la edad con la clave `state|needs_decision`, así que un `acuse` que aparece sin cambio de estado heredaría una edad vieja. La clave pasa a `state|needs_decision|rule|ack`, tomada de la vista ya construida (que tiene `flow`), no de `SessionInfo`. Cambiar de motivo reinicia la edad; el primer avistamiento es `null` (`sin edad`).

### 4. `Flow.candidate` aditivo, para el comando exacto

`Flow` suma `candidate: Option<String>` (el SHA-256 completo que ya se usa para el binding). Es un hash de contenido, no un secreto, y sólo viaja a una página autenticada. Sin él, el comando de acuse no se puede copiar completo y quedaría a medias.

### 5. UI: filas con edad, salto y copia

- Fila: `permiso · fan1 · hace 3m`; el `label` y la edad son texto, y toda la fila es un botón `ir`.
- `ir`: si la sesión ya está en una pestaña, la activa; si no, la agrega (respetando el tope de 3 de 0178). Si la sesión está cerrada, no agrega: muestra `sesión cerrada`.
- Si el motivo es `acuse`, un botón `copiar acuse` copia `harpe review ack --candidate <sha> --approve` al portapapeles, con aviso `copiado`. No ejecuta nada.
- Se muestran **8 filas** con `+N` al pie (el estado trae hasta 12); el encabezado dice `bandeja (N)`.
- Vacío: `sin pendientes`.

### 6. Móvil: cuarta pestaña, sin duplicar la lista

En ≤720 px la barra suma `bandeja`. Es la **misma** sección de la columna derecha, no una copia: con `app.dataset.tab = "inbox"` el CSS muestra la columna derecha y oculta evidencia y diff; con `tab = right` muestra evidencia y diff. Sin mover nodos, sin otra fuente de datos, sin scroll horizontal a 390 px.

### 7. Permisos: nada nuevo, y ninguna acción que escriba

Leer, saltar y copiar no requieren flag. No hay acuse ni marcado de tarea desde la web porque no hay RPC: el acuse es un archivo que escribe la CLI (`review ack --approve`) y las tareas son Markdown que edita `tasks update`. Se documenta como límite y se deja el comando copiable. `--allow-input` no interviene: la bandeja no envía teclas.

## Alcance explícito

- Sin endpoints nuevos, sin flags nuevos, sin cambios en `/config`, `bots.json`, esquemas, daemon ni protocolo.
- Sin acuse ni actualización de tareas desde la web (no hay RPC); sólo saltar y copiar.
- Sin notificaciones push ni escritorio; la bandeja se ve al abrir la home.
- Sin historial de pendientes ni «marcar como leído».
- Sin bandeja global fuera de la home.
- Sin cambios en el poll (5 s) ni en el deadline (900 ms).

## Tests

Unitarios (`serve/state/tests.rs`, lib de `harpe-tui`, +5):
1. `reasons_for`: `flow.rule == "ack-required"` agrega `acuse`; una sesión con `permiso` y `acuse` no repite motivo y sigue siendo una fila.
2. Orden: `permiso` antes que `error`, `error` antes que `acuse`, `acuse` antes que `cerrado`; dentro del motivo, la más vieja primero.
3. `Ages`: cambiar `rule` de `working` a `ack-required` reinicia la edad a `None`; el mismo `rule` la conserva.
4. `Flow.candidate` aparece cuando hay candidato y es `None` cuando la revisión está off.
5. La bandeja no cambia si `daemon.ok` es falso (sesiones vacías → bandeja vacía).

HTTP (`tests/serve.rs`, mismo target, +2):
6. `/api/state` autenticado trae `inbox` con `acuse` y `candidate` cuando hay ese paso; sin token 401.
7. Con el daemon caído, `/api/state` responde 200, `daemon.ok: false` e `inbox: []`.

UI (`tests/home_ui.rs`, mismo target, +3) con navegador:
8. Con datos, la fila muestra `label`, motivo y edad (`hace …` o `sin edad`), y `bandeja (N)` en el encabezado.
9. Sin datos, `sin pendientes`; el botón `copiar acuse` no aparece si no hay `acuse`.
10. `ir` sobre una fila agrega/activa la pestaña de esa sesión; a 390 px la pestaña `bandeja` muestra la lista sin scroll horizontal.

Targets: **159 hoy → 159**. No hay archivo de test nuevo; la lógica va a `state` (lib) y la UI a `home_ui`. Si el Programador prefiere un `home_inbox.rs` propio, sería 160, pero no agrega cobertura: los dos targets ya cubren esto.

## Verificación (Windows, PTY real)

1. `cargo test -p harpe-tui --test home_ui --test serve` y `target/verify-all.ps1` en 159.
2. Sesión con un agente pidiendo permiso: la home muestra `permiso · <label> · hace 3m`; `ir` activa su pestaña.
3. Panel con RDD en `ack-required`: aparece `acuse` con su edad; `copiar acuse` deja el comando exacto (con el SHA completo) en el portapapeles; ejecutarlo en la CLI cambia el paso a `entregar` y, tras el poll, la fila desaparece.
4. Un delegado cerrado y uno con error: aparecen `cerrado` y `error` en ese orden.
5. Recargar a los 30 s: las edades siguen creciendo, no se reinician.
6. A 390 px: pestaña `bandeja` con la lista, sin scroll horizontal; `evidencia` y `diff` siguen en su pestaña.
7. Daemon apagado: `daemon no responde` y bandeja vacía, sin filas viejas.

## Consecuencias

- La home empieza a cerrar el circuito de RDD: el paso `ack-required` se ve donde se trabaja, con la edad y el comando listo para pegar. No se automatiza el acuse porque sería inventar un RPC y una escritura nueva.
- La bandeja sigue siendo una sola fuente (`/api/state`) para la home y para la TUI, con la diferencia de que la web no tiene colas ni actividad del mux (ya documentado en 0.3b).
- La edad ahora es del **motivo**, no sólo del estado: un acuse recién aparecido no hereda la edad del bloqueo anterior.
- El costo es un campo aditivo (`candidate`) y una clave de edad más fina; nada de daemon, nada de flags.
- Queda afuera, explícito: acusar desde la web y mover tareas. Si el dueño los quiere, son piezas con su propio RPC y su propio flag de escritura.
