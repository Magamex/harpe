# 0141 — Editar un mensaje en cola

Fecha: 2026-12-03
Estado: implementado; verificado y commiteado en `8cd9e48`

## Contexto

`0128` dejó la cola por panel con `i` y `0131` el editor multilínea. Para
corregir un mensaje ya encolado sólo se podía borrarlo con `x` y volver a
escribirlo, perdiendo su posición en el FIFO y el momento de encolado. En una
cola de varios mensajes eso reordena el trabajo.

La pieza debía editar el texto sin cambiar el id, el orden ni el estado de
drenaje, y no crear un mensaje nuevo.

## Decisión

1. **`Queue::replace(id, text, supports_paste)`** aplica las mismas reglas de
   `enqueue_with` (2.000 caracteres, 40 líneas, controles, vacío y pegado)
   sobre el mensaje existente. Conserva `id`, posición FIFO y `sent_in_idle`; si
   la validación falla, no toca el mensaje. Un id inexistente devuelve
   `el mensaje ya no está`.
2. **`Editor::load(text)`** carga el texto con el cursor al final y el scroll en
   la última línea, para reeditar desde donde termina el mensaje.
3. **UI en `Prefijo+i`:** el editor raíz no cambia (`F2` encola). En la lista,
   `e` carga el seleccionado y marca edición; `F2` guarda con `replace` y vuelve
   a la lista; `Esc` cancela sin cambiar. Si el mensaje ya drenó, `F2` avisa
   `el mensaje ya no está` y no crea otro. `x` borra, `Enter` hace steer y
   `Tab`/`Esc` siguen como antes.
4. **Títulos y pies:** al editar, el título es
   `cola: <label> · N · editando mensaje` y el pie
   `F2 guarda · Esc cancela`. La lista muestra
   `j/k · x borra · e edita · Enter enviar ya · Esc editor`. El éxito avisa
   `mensaje actualizado`; un multilínea en un panel sin pegado devuelve
   `el panel no acepta pegado` y conserva el original.
5. **Un texto igual es un no-op válido:** `replace` escribe el mismo contenido y
   no genera un mensaje nuevo ni altera el orden.

## Alcance explícito

- Una tecla en la lista (`e`); sin `--json`, dependencias, daemon, protocolo ni
  modelo.
- No se crean mensajes nuevos desde `e` ni se cambia el orden, el id o el
  drenaje.
- Sin persistencia; la cola sigue en memoria.
- No se toca el PTY ni el camino de envío.
- **Matiz del pegado:** el editor recorta un pegado a 2.000 caracteres o 40
  líneas antes de llamar a `replace`; por eso un pegado de 2.001 no llega a
  rechazarse, se guarda recortado con el aviso de recorte.
- **Matiz del drenaje:** la cola sigue enviando un mensaje por transición
  `Working → Done`; editar no adelanta ni atrasa ese envío.

## Tests

- `crates/harpe-tui/tests/queue_edit.rs` NUEVO, 4/4: edición del primero de dos
  conservando orden, id y drenaje; rechazo de texto inválido y de pegado sin
  tocar el original; texto igual; mensaje ya drenado.
- `queue` 7/7, `broadcast` 5/5 y `multiline` 5/5 sin regresión; la lib de
  `harpe-tui` pasa a 148/148.
- `verify-all` pasa de 130 a 131 targets y queda en verde.

## Verificación (Windows, 2026-12-03)

- PTY real: editar el primero de dos, `F2`, lista con el texto nuevo y el orden;
  el drenaje envía el nuevo y después el segundo (con un panel que hace
  `Working → Done`; con `cmd` el segundo espera porque sigue `Done`); `Esc`
  cancela; texto igual no-op; multilínea rechazada en `cmd`; 80 columnas; `x`,
  `Enter`, `Tab`, `Esc` y regresiones.
- `verify-all` 131/131; `fmt`, `clippy -D warnings` y `build --release` en verde.

## Consecuencias

- Corregir un mensaje encolado deja de costar borrarlo y reescribirlo: se
  conserva su lugar y su estado.
- El id y el FIFO estables mantienen el drenaje predecible; un mensaje ya enviado
  no se recrea.
- La validación es la misma que al encolar, y el editor avisa antes de guardar
  cuando el panel no acepta pegado.
- El recorte del pegado es del editor, no de `replace`; un pegado enorme se
  guarda recortado con aviso en vez de rechazarse.
- Persistencia, historial de ediciones o edición masiva serían otra decisión.
