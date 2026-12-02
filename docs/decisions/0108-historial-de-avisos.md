# 0108 — Historial de avisos

Fecha: 2026-12-02
Estado: implementado; verificado y commiteado en `b3a8e65`

## Contexto

`0095` dio al mux un toast de una línea y cuatro segundos. Es bueno para
confirmar una acción mientras ocurre, pero un error de retiro, un fallo de
`prune`, un portapapeles ocupado o un aviso de decisión que pasa mientras el
operador mira otro panel se pierden. `0104` resolvió ese problema dentro del
inventario con un detalle a demanda; el resto del mux no podía releer nada.

El mux tiene un único punto de paso para los avisos (`set_notice`) y un
`Option<(String, Instant)>` para el toast. La pieza fue guardar además las
últimas entradas y darles una vista, sin tocar daemon, protocolo ni archivos.

## Decisión

1. **Un registro en memoria, últimos 20.** `NoticeLog` guarda el aviso actual
   (para el toast) y un `VecDeque` de hasta 20 entradas `{ texto, instante }`, la
   más nueva primero. `set_notice` conserva su contrato y hace las dos cosas; el
   texto se acota a 512 con `flat_bounded`. Al pasar de 20 se descarta la más
   vieja; sin deduplicación.
2. **El toast no cambia:** una línea de cuatro segundos con `clip_tail`, la
   última entrada; el historial no lo pisa ni lo alarga y no hay marcador de
   historial.
3. **`Prefijo + h` abre el overlay** (`MuxAction::History`; `?` es ayuda y `h`
   estaba libre), sólo si no hay picker, ayuda o modo copia. Centrado como la
   ayuda, título `Avisos · N`, lista `hace N · texto` (más nueva arriba), `j`/`k`
   o flechas, `Enter`/`i` detalle, `y` copiar y `Esc`/`h` volver.
4. **El tiempo es relativo:** `age_label(elapsed)` da `ahora`, `hace N s`,
   `hace N min` o `hace N h`, calculado con `Instant` en el dibujo; sin fecha ni
   zona horaria.
5. **Detalle a demanda (patrón `0104`):** la lista acota al ancho; `Enter`/`i`
   abre `Aviso · detalle` con el texto completo envuelto por caracteres (sin
   partir rutas ni comandos), `j`/`k` desplazan si hace falta, `y` copia el texto
   completo y el pie muestra `copiado: N bytes` (no agrega entrada ni mueve el
   cursor); un fallo del portapapeles se muestra en el pie.
6. **La ayuda y el volcado de teclas:** la línea de `g` pasa a
   `decisión anterior · h historial de avisos` (cabe en 64, sin fila nueva);
   `harpe keys --view mux` imprime `h historial`. `?` sigue abriendo la ayuda;
   picker e inventario no cambian.
7. **Sin persistencia, búsqueda ni niveles.** El historial muere con el mux y no
   tiene búsqueda, filtro, niveles ni categorías; sin daemon, protocolo, modelo,
   hooks ni configuración global.

## Alcance explícito

- No se guarda el historial en disco ni se comparte entre mux; no hay fecha
  absoluta ni zona horaria.
- No se agrega búsqueda, filtro, niveles ni categorías: es una lista cronológica
  de 20.
- No se cambia el toast.
- No se abre el historial sobre el picker, la ayuda, la copia o un modal; esas
  capas tienen su propio feedback (`0104` para el inventario).
- No se copia automáticamente nada; `y` es explícito y sólo copia el texto
  enfocado.
- No se guardan tokens, notas, handoff ni contenido de paneles; sólo el texto
  que ya iba al toast.
- Sin daemon, protocolo, modelo, hooks ni configuración global.

## Tests

- `crates/harpe-tui/src/history.rs` NUEVO (módulo de la lib, sin target nuevo)
  con 2 contratos: `the_notice_log_keeps_the_last_twenty_and_the_current` (25
  avisos dejan 20, más nueva primero, actual igual al último, texto ≤512 y la
  más vieja descartada) y `age_and_detail_keep_the_history_readable` (`age_label`
  cubre ahora, segundos, minutos y horas, y el detalle envuelve un texto largo
  sin partir caracteres).
- `mux_run.rs`: `tasks_or_notice` y el test de `gate_input` usan
  `NoticeLog`/`.current`; el número de tests de `mux` no cambia. La lib de
  `harpe-tui` pasa de 40 a 42.
- `keys_cli` 3 con la aguja `h historial`; `help_overlay` 6 con la misma aguja y
  la línea nueva.
- `picker_filter` 61, `delegated_panel` 5, `delegate` 24, `value` 7, `list` 5,
  `delegate_prune` 2 y `delegate_list` 3. `OK targets: 110`.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all` en verde.

## Verificación (Windows, 2026-12-02)

- Mux 118x37 con 3 paneles: cinco avisos (`ayuda cerrada`, `layout guardado`,
  `sin avisos pendientes`, `modo copia…`, `copia cerrada`); pasado el toast,
  `Ctrl+B h` → `Avisos · 5`, más nuevo arriba con `hace 12 s`, `hace 21 s`,
  `hace 31 s`, `hace 1 min` y `hace 2 min`; `j`/`k` y `Enter`/`i` abren el
  detalle de cada uno.
- Error largo (276 bytes): `Enter` → `Aviso · detalle` en 5 líneas a 80 columnas
  y 4 a 118; `y` → `copiado: 276 bytes` y el portapapeles tiene exactamente 276
  caracteres (cabeza `perfil.json: perfil desconocido…`, cola
  `…at line 1 column 265`); `Esc` vuelve y `Esc`/`h` cierra.
- Capas: con picker, ayuda o modo copia abiertos, `Ctrl+B h` no abre; cerrados,
  sí. Con el historial abierto, `Ctrl+B c` no abre el picker.
- Toast: visible a 1 s, desaparecido a ~4 s; la entrada sigue en el historial.
  Tras 27 avisos, `Avisos · 20`: quedan los 20 últimos.
- `?` sigue abriendo la ayuda con
  `g  decisión anterior · h historial de avisos`; `harpe keys --view mux` lo
  imprime; picker e inventario sin cambios.
- A 80 y 118 columnas el overlay y el detalle caben, envuelven y no pisan filas
  ni el toast. Pies: lista
  `j/k mover · Enter/i detalle · y copia · Esc/h vuelve`; detalle
  `y copia · i/Esc vuelve`.
- **Límite:** sólo los avisos del mux (`set_notice`) entran al historial. Los del
  picker (`retirada:` del inventario, `copiado:` del picker, refresco) viven en
  el pie o el inventario y su detalle es el de `0104`; no se duplican en
  `Avisos`.

## Consecuencias

- Un error o una confirmación del mux deja de perderse: los últimos 20 avisos se
  pueden releer, detallar y copiar sin salir del mux.
- El toast mantiene su función inmediata y el historial es una capa aparte; no
  hay cambios en las acciones ni en el daemon.
- El historial es por ejecución y no persistente: reiniciar el mux lo borra.
- La `h` del prefijo no choca con ayuda, picker, inventario, detalle ni copia; la
  ayuda conserva su tabla sin filas nuevas.
- El feedback del picker sigue en su capa (pie más `i detalle`); el historial es
  del mux, no del overlay.
- Historial persistente, búsqueda o niveles serían otra decisión.
