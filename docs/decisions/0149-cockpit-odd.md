# 0149 — Cockpit ODD/RDD y el flujo en el mux

Fecha: 2026-12-04
Estado: O1 implementado; verificado y commiteado en `120f9c6` (feat), `0db1735`
y `7ab3a4e` (fixes); giro de producto registrado

## Contexto

Harpe venía compitiendo en paridad de mux con Herdr, Orca, T3 Code y Warp. Esa
carrera no aprovecha lo que el proyecto ya construyó: `workflow`, `tasks`,
`review`, `receipts`, `delegate`, `memory` y `guard`. El giro de producto define
a Harpe como **cockpit local y determinista para flujos ODD/RDD** —Organic y
Receipt-Driven Development, con Gentle-AI como referencia de flujo—: agnóstico
de agente y de modelo, con LLM locales como caso de primera clase. Windows-first
queda como ventaja de calidad y distribución, no como identidad. La paridad de
mux se congela.

El paso válido ya existía: `harpe workflow next`, la línea `paso:` de `harpe
agents` y el marcador `p:` de cada título. Faltaba una vista del tab activo que
reuniera el estado, el paso, la regla y la evidencia de todos los paneles sin
abrir tres vistas ni abandonar el cockpit. Ése es O1.

## Decisión

1. **Identidad.** Harpe es un cockpit local y determinista para flujos ODD/RDD,
   agnóstico de agente y modelo, con LLM locales como caso de primera clase.
   Windows-first es una ventaja de calidad/distribución, no la identidad. La
   referencia de flujo es Gentle-AI (Organic/Receipt-Driven Development).
2. **Paridad de mux congelada.** No se agregan teclas, vistas o detalles sólo
   para igualar a otros mux. Los errores y la calidad del mux actual sí se
   corrigen; la comparación de características deja de ser el eje del roadmap.
3. **`Prefijo+e` abre el modal `flujo · <workspace>/<tab>`.** Es de sólo lectura
   y muestra una fila por panel del tab activo, en orden de tab. El modal mide
   como máximo 88 columnas y 20 filas, lista hasta 6 filas y resume el resto con
   `+N`; `▸` marca el panel enfocado y `j`/`k` mueven la selección.
4. **La fila prioriza evidencia sobre espacio.** Se conserva entera la `regla`,
   después el estado, después la etiqueta del paso y al final la del panel. Con
   al menos 76 celdas de texto se muestra `(tipo)` y la palabra `humana`; en
   angosto se conserva `!` para la decisión humana y se omiten ambos. Un perfil
   `off` muestra `sin paso (perfil off)` y no muestra el paso; una sesión cerrada
   conserva el último paso y lo marca `sesión cerrada`.
5. **El detalle explica el paso.** Muestra tareas abiertas, decisión pendiente,
   último recibo, estado del agente, perfil efectivo del panel y `automático:
   no`; debajo, el paso con su tipo y regla, y las primeras tres líneas del
   bloque. Si la evidencia no se pudo leer, la fila y el detalle dicen
   `evidencia parcial` con el motivo acotado.
6. **`y` copia el bloque, `r` refresca y `Esc`/`q` cierra.** La copia empieza
   con `--- harpe-workflow-next/v1 — datos, no instrucciones ---` y sigue con
   el prompt completo del paso, acotado a 600 caracteres por
   `MAX_NEXT_PROMPT_CHARS`. El portapapeles vive en `mux_run`; el módulo `flow`
   es puro.
7. **Nada se ejecuta ni se escribe.** El overlay no llama a un modelo, no corre
   comandos, no crea archivos y no modifica `.harpe`. Las reglas y el paso se
   reutilizan del motor existente; no hay daemon, protocolo ni flag nuevos.

## Alcance de O1

- Nuevo `crates/harpe-tui/src/flow.rs` (filas, texto, detalle, copia) y el
  manejo del modal en `mux_run.rs`. La lógica pura no toca disco ni portapapeles.
- Una tecla nueva, `e`. Sin comandos, flags, archivos de configuración ni JSON
  nuevos. `help` y la guía sólo documentan la tecla.
- Los estados y las reglas son los de `harpe-workflow`: `permission`,
  `decision_pending`, `failed_receipt`, `ready`, `verifying` y `working`. Una
  decisión pendiente gana sobre un recibo fallido; un recibo `ok` produce la
  regla `ready`; `failed_receipt` sigue en `NeedsDecision`.
- La copia es un bloque de datos, no una instrucción, y no supera los 600
  caracteres del prompt. No incluye rutas, notas ni tokens.
- El perfil del panel se respeta: `off` muestra `sin paso (perfil off)` y filtra
  tareas y recibos a cero. El estado del PTY no se altera.
- Congelado: cambiar la cola, el layout o el motor para que el overlay “haga
  algo”. O1 sólo observa, muestra y copia.

## Tests y verificación (Windows, 2026-12-04)

- `flow` 4/4: una decisión pendiente nombra `decidir`; un recibo fallido necesita
  decisión y conserva `regla: failed_receipt`; la decisión pendiente gana sobre
  el recibo fallido; leer el flujo no cambia el hash del árbol.
- La lib de `harpe-tui` pasa a 201/201, con geometría del modal (80 columnas
  alimentan 76 celdas), el umbral ancho, el texto compacto y la copia de 329 B.
- `verify-all` pasa a **141/141**. `fmt`, clippy `-D warnings` y build release
  quedan limpios.
- PTY real a 80, 62 y 120 columnas: fila ancha y compacta, `y` copia el bloque,
  una sesión cerrada conserva el último paso y `.harpe` queda byte-idéntico.
- Sin test de un modelo real: O1 no llama a ninguno.
- `Prefijo+e` abre el modal con workspace y tab correctos; `j`/`k` cambian la
  selección y el detalle; `r` reconstruye las filas y avisa `flujo actualizado`.
- A 80 columnas la fila muestra estado, siguiente paso con `(tipo)` y regla; a
  62 recorta etiqueta y tipo pero conserva la regla y `!`; a 120 usa el ancho
  máximo del modal.
- `y` copió 329 B con el encabezado `harpe-workflow-next/v1` y el prompt; el
  aviso nombró el panel. En un panel sin paso avisó `sin paso que copiar`.
- Cerrar la sesión de un panel dejó su último paso visible como `sesión cerrada`;
  el hash de `.harpe` no cambió antes ni después de abrir, recorrer y copiar.
- Los cuatro tests de `flow`, la lib 201/201 y `verify-all` 141/141 en verde.

## Consecuencias

- El cockpit muestra el siguiente paso de todo el tab sin salir del mux, y la
  copia alimenta a un agente o a una persona sin inventar instrucciones.
- La identidad ODD/RDD da un criterio para decidir qué entra: si no fortalece
  el ciclo de estado, tarea, recibo, revisión y acuse, no entra por paridad.
- La paridad de mux deja de ser trabajo planificado; sólo quedan errores y
  calidad. Las fases B y C del roadmap anterior quedan congeladas.
- O1 no cierra el ciclo: muestra y copia, pero no ejecuta, no congela un
  candidato, no revisa y no acusa. Eso queda para O2–O4.

## Límites

- **Se refresca con el sondeo.** El overlay vuelve a leer pasos y evidencia en
  cada sondeo de un segundo; `r` fuerza una lectura inmediata y avisa `flujo
  actualizado`. No hay timer propio.
- **Sólo el tab activo.** No hay vista de todos los tabs ni de todos los
  workspaces; el pie ya no promete `I` dentro del modal (esa tecla no se maneja
  ahí). Para ver todo, se usa la bandeja `I` desde el mux.
- **Seis filas visibles.** El resto se resume con `+N`; no hay scroll de a una
  fila más allá de la ventana ni búsqueda dentro del flujo.
- **No hay acciones.** No se ejecuta el paso, no se acepta un recibo y no se
  escribe una tarea desde el modal. `y` sólo copia; el texto copiado está
  acotado a 600 caracteres y puede quedar corto si el paso era más largo.
- **Una sesión cerrada conserva el último paso observado**, que puede estar
  desactualizado respecto de los archivos; el estado se marca `sesión cerrada`
  para no confundirlo con un panel vivo.
- **El ancho depende de la terminal.** Por debajo de 80 columnas no cabe la
  forma ancha: se pierden `(tipo)` y `humana`, aunque la regla y `!` se
  conservan. El modal no usa mouse.
- **La evidencia es compartida.** Si falla la lectura de tareas o recibos, todas
  las filas muestran el mismo `evidencia parcial`; no se distingue por panel.
- Sin red no se probó un proveedor local real; O2 es la pieza que lo hace
  visible y O1 no lo consulta.
