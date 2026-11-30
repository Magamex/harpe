# 0060 — Filtro literal en la barra lateral de agentes

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `1ad6692`

## Contexto

Tras `0059`, `harpe agents` puede copiar el id y el detalle de la fila
seleccionada, pero para llegar a una sesión concreta sigue siendo necesario
recorrer la lista con `j`/`k` o con clics. Con un daemon que conserva varias
sesiones —las del flujo propio suelen tener ids largos y comandos parecidos— ese
recorrido es lento y propenso a adjuntar la fila equivocada.

El visor y el mux ya tienen búsqueda literal acotada (`0051`, `0055`) y el
sidebar tiene copia (`0059`). Esta pieza añade al sidebar un filtro sobre las
filas ya recibidas de `session.list`, sin tocar el daemon ni inventar datos.

## Decisión

1. **Una barra, `/`.** Con el filtro cerrado, `/` abre una barra limpia sobre el
   pie del panel de agentes. Con la barra abierta, cada carácter —incluidos
   `q`, `y` y `c`— se escribe en la consulta; `Backspace` recorta, `j`/`k` y
   flechas recorren sólo las filas visibles, `Enter` adjunta la fila visible y
   `Esc` cancela. modified keys y key-releases se ignoran, así que los atajos
   del terminal siguen significando lo mismo.
2. **Literal, case-insensitive y sobre lo ya visible.** La consulta se compara
   en minúsculas con el `id`, la etiqueta y el comando de cada `AgentRow`. No hay
   regex, expansión de comodines ni lectura de archivos: el conjunto de filas
   sigue siendo el que entregó el daemon. `render_search_bar` dibuja el mismo
   estilo de barra que el visor y el mux, con marcador `?i/n` o `?0` si la
   consulta no deja filas.
3. **La selección es un id, no un índice.** `AgentDashboard` guarda el índice
   visible, pero cada poll de `session.list` vuelve a localizar la fila por su
   id antes de recalcular el filtro. Un reordenamiento del daemon no mueve al
   agente que se estaba mirando; `Esc` conserva esa fila y restaura la lista
   completa. Reabrir con `/` empieza siempre con la consulta vacía (`restart`).
4. **Acotado por construcción.** La consulta comparte `MAX_QUERY_CHARS` (64)
   con la búsqueda del visor; el marcador y la barra tienen el mismo límite de
   anchura. `agents_filter_action` es una tabla pura en `harpe-client::help`,
   reutilizada por la ayuda de agentes y por `harpe keys`, de modo que el texto
   de las teclas y el comportamiento no pueden divergir.
5. **Sin efectos laterales.** El filtro no crea, cierra ni adjunta sesiones por
   sí solo; `Enter` es la única acción que adjunta, y lo hace sobre la fila ya
   seleccionada. No hay daemon nuevo, protocolo, hooks, configuración global,
   escritura, dependencias ni llamada a modelo.

## Alcance explícito

- Con la barra abierta, `q` es texto: para salir de la vista hay que cerrar el
  filtro con `Esc` y luego pulsar `q`/`Esc`.
- El marcador `?0` con la consulta vacía es intencionado: la barra indica que
  todavía no hay búsqueda, no que falten filas.
- La navegación dentro del filtro se acota en los extremos; no da la vuelta.
- El filtro no sobrevive a un desadjunte: al volver de `attach_view` la barra
  está cerrada y la lista completa.

## Tests

- `crates/harpe-tui/tests/agents_filter.rs`: 7 contratos nuevos — tabla de
  teclas (apertura, caracteres, backspace, movimiento, attach, cierre,
  modificadores y releases); búsqueda literal sobre id/etiqueta/comando;
  navegación entre visibles y conservación de la selección al cancelar; consulta
  sin coincidencias sin fila que adjuntar; tope de 64 caracteres; estabilidad
  del id ante un poll que reordena las filas; barra dibujada y retirada en un
  `TestBackend`.
- `agents_help.rs` y `keys_cli.rs` comprueban que la ayuda y el volcado nombran
  `/` y `filtrar`.
- `verify-all.ps1`: `OK targets: 101`, `Failed targets: 0`. `fmt --check`,
  `clippy -D warnings` y `build --release` en verde.

## Verificación (Windows, 2026-11-30)

- Tests primero: el contrato nuevo falló antes de la implementación con
  `no method named filter_start found for struct AgentDashboard` y
  `no field filter on type AgentDashboard`; la primera versión de la tabla de
  teclas también obligó a añadir el parámetro `open` para distinguir `/` de un
  carácter escrito dentro de la barra.
- PTY real con un daemon privado y tres sesiones `cmd.exe`: `/codex` mostró
  `/codex  ?1/1` y el detalle pasó a `dos-codex.cmd`. Con la barra abierta, `q`
  se escribió en la consulta (`/codexq  ?0`) sin salir; `Backspace` y `Esc`
  retiraron la barra y conservaron el detalle de `dos-codex`.
- Reabrir mostró `/  ?0` limpio y `Enter` adjuntó esa fila: el PTY hijo mostró
  `DOS-CODEX`. El daemon privado y las terminales de verificación quedaron
  cerrados.

## Consecuencias

- `harpe-client::help` pasa a ser dueño también de la tabla del filtro; la
  ayuda de agentes, `harpe keys` y el bucle comparten una sola definición.
- Cualquier cambio en `AgentRow` que añada un campo buscable debe incluirse en
  `AgentFilter::recompute` para que `/` siga encontrando lo que se ve.
- El sidebar y el visor comparten el dibujo de la barra y el tope de consulta,
  pero no el estado: son vistas distintas con vidas independientes.
