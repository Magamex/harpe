# 0128 — Cola de mensajes por panel

Fecha: 2026-12-03
Estado: implementado; verificado y commiteado en `b68e854`

## Contexto

`Prefijo+P` compone un prompt y lo pega en el panel, pero no envía: el operador
tiene que esperar a que el agente esté idle y apretar Enter. Si el agente está
trabajando, el pegado queda en el buffer del PTY y puede mezclarse con la salida
en curso; escribirle mientras trabaja no es fiable.

La primera pieza que escribe en el panel necesitaba una regla explícita: texto de
la persona, un mensaje por transición a `Done` y la posibilidad de adelantar el
envío con confirmación. Nada de un modelo decidiendo qué decir ni de
`delegate_send`.

## Decisión

1. **Módulo puro:** `queue.rs` define `Message { id, text }`,
   `Queue { entries, sent_in_idle }`, `Drain { None, Send(String) }` y
   `decide(queue, state, prev)`; la cola aporta
   `enqueue/remove/discard/is_empty/len/entries`.
2. **Topes y validación:** 5 mensajes y 500 caracteres. El sexto se rechaza
   (`cola llena (5/5): enviá o borrá uno`); a 501 se recorta; vacío
   (`mensaje vacío`) y controles (`el mensaje no admite controles`) se rechazan
   al teclear.
3. **Encolar no envía:** `Prefijo+i` abre el overlay del panel enfocado y `Enter`
   en el editor encola. `P` sigue siendo paste-only y no cambia.
4. **Drenaje por transición:** se envía un mensaje por transición
   `Working → Done` del panel enfocado. Permanecer en `Done` no repite; salir de
   `Done` resetea la marca. Encolar estando ya en `Done` sale en el siguiente
   sondeo (≤250 ms). El steer explícito sólo existe en la lista: `Enter` y
   confirmación `y/N`.
5. **Estado en memoria:** `queues: HashMap<String, Queue>` por id de panel;
   sobrevive a cambiar de tab y sólo drena el panel adjunto. Al morir la sesión
   o al cerrar/retirar el panel (aunque la sesión siga viva) se descarta con
   `cola descartada: <label> (N mensajes)`; al salir del mux se pierde.
   `prev_states` guarda la transición.
6. **UI:** título del overlay `cola: <label> · N`; editor
   `Mensaje: <texto> {N}/500` con pie `Enter encola · Tab lista · Esc cierra`;
   lista `1. <texto>` con pie `j/k · x borra · Enter enviar ya · Esc editor`, o
   `cola vacía`; confirmación `enviar ya: <texto>? y/N`; indicador en el título
   del panel `· N en cola`; avisos `mensaje en cola` y
   `enviado a <label>: <primeros 40>`. Editor y confirmación conservan contador
   y `y/N` con textos largos: recortan por la izquierda con `…`
   (`Mensaje: …xxxx 500/500`, `enviar ya: …texto? y/N`).
7. **Pegado seguro:** un `Paste` con el overlay de cola abierto se agrega al
   editor (controles a espacio, tope 500) y no se reenvía al panel; con la lista
   o la confirmación abierta se ignora; con cualquier otro overlay (diff,
   comparar, copia, búsqueda, rename, picker, ayuda, historial, confirmación)
   tampoco se reenvía.
8. **Envío por el camino del teclado:** `send_bytes` del panel adjunto con el
   texto y después el Enter de `key_to_bytes`, igual que si se tecleara. No se
   usa `delegate_send`, no hay bracketed paste y el texto no se parte; un panel
   delegado usa su conexión y token y no toca al humano.

## Alcance explícito

- Una tecla nueva (`i`); sin `--json`, dependencias, daemon, protocolo, detector
  ni modelo nuevos.
- Sin persistencia, multilínea, broadcast, programación por hora, historial de
  enviados ni reintentos.
- Una línea por mensaje y sin filtro de secretos: no se persiste ni se exporta.
- El texto se escribe en el panel sólo cuando la persona lo encoló o confirmó el
  steer; el resto del tiempo el mux sigue sin enviar nada solo.
- La cola se descarta al cerrar el panel aunque la sesión siga viva.

## Tests

- `crates/harpe-tui/src/queue.rs`, unitarios 6/6: FIFO por transición, `Done`
  único, reset, descarte, topes y `remove`.
- `crates/harpe-tui/tests/queue.rs` NUEVO, 6/6 con daemon real: transición y
  texto que llega, dos mensajes uno por transición, steer `y/N`, cierre con
  pendientes, cinco en orden y sexto rechazado, y delegado por su conexión.
- `keys_cli` 3/3 con `i cola`.
- `verify-all` pasa de 118 a 119 targets y queda en verde.

## Verificación (Windows, 2026-12-03)

- PTY real: editor de cola, pegado multicarácter sin fuga al panel, envío en
  `Done`, lista y steer corto, 500 caracteres con contador visible y 80 columnas.
- Los casos de `Working → Done` largo y descarte quedaron cubiertos por la
  integración con daemon: el agente alterna demasiado rápido para retener la cola
  en una PTY manual.
- `verify-all` 119/119; `fmt`, `clippy -D warnings` y `build --release` en verde.

## Consecuencias

- Escribir durante el trabajo deja de depender de acertar el momento: el mensaje
  espera en la cola y sale en la transición a idle.
- Es la primera pieza que escribe en el panel, y lo hace sólo con texto de la
  persona, un mensaje por transición o un steer confirmado.
- La cola es por panel y en memoria: cambiar de tab no la pierde, cerrar el panel
  o el mux sí.
- El pegado queda contenido: con un overlay abierto no se filtra al PTY.
- Sin `delegate_send` ni bracketed paste, el mismo camino del teclado mantiene
  las garantías de tokens y conexión.
