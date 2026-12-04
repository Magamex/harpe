# 0145 — Bandeja con edad y actividad

Fecha: 2026-12-04
Estado: implementado; verificado y commiteado en `b328929`

## Contexto

La bandeja (`0132`) decía qué paneles esperan —permiso, error, cola o cerrado—,
pero no cuánto llevan así ni qué dijeron al final. Para decidir a quién atender
primero, el operador tenía que abrir cada panel.

La pieza agrega edad y actividad sin un timer propio, sin persistencia y sin
notificaciones: se calcula al dibujar, con los datos que ya llegan por
`session.list` y el tab activo.

## Decisión

1. **Reloj de tres mapas:** `activity.rs` define `Activity` con `condition`
   (inicio del estado o flag), `output` (último cambio de bytes o líneas),
   `last_line` (sólo el tab activo) y `prev`. `observe(infos, now)` compara
   `(state, needs_decision, bytes, lines)`, reinicia lo que cambió y poda ids
   ausentes.
2. **Última línea sólo del tab activo:** el mux llama a `clear_lines` antes de
   repoblar en cada pasada, así un tab que quedó oculto no conserva texto viejo.
   `note_line(id, line)` registra la última línea no vacía del tab activo.
3. **Edad fija de cinco columnas:** `format_age` devuelve cuatro caracteres más
   un separador (`  9s`, ` 59s`, `  3m`, ` 59m`, `  2h`, ` 23h`, `  1d`, ` 99d`);
   nunca cambia de unidad antes del límite.
4. **Orden:** `InboxRow` gana `age`, `output_age` y `last`; `collect` recibe la
   `Activity` y `now`. Se mantiene la prioridad actual (permiso → error → cola →
   cerrado) y, dentro del grupo, la edad mayor primero; el empate sigue estable
   por workspace, tab, posición e id.
5. **Fila:** la edad va a la derecha en cinco columnas (`—` si no hay) y el
   `place` se recorta antes que la edad, para que la edad no sea lo que
   desaparezca a 62 columnas.
6. **Detalle de la fila seleccionada:** edades primero,
   `actividad: hace 4s · espera: hace 3m · última: <texto>`, o
   `espera: … · última`, o sólo `última`.
   Un tab oculto muestra `última: sin vista (tab no cargado)`; el activo sin
   salida, `(sin salida todavía)`. El texto va a 60 y se recorta.
7. **Sin estado nuevo:** no hay timer propio; la edad se calcula al dibujar y
   `r` refresca sin reiniciar. Sin persistencia, notificaciones ni filtros por
   edad; tampoco última línea para tabs ocultos.

## Alcance explícito

- Sin tecla nueva, `--json`, dependencias, daemon, protocolo ni modelo.
- La edad es de la condición, no del panel; el output tiene su propia edad.
- La última línea sólo existe para el tab activo; un tab oculto no la tiene.
- Sin historial, métricas ni filtros por edad.
- No cambia la prioridad de motivos ni el tope de 12 filas.

## Tests

- `crates/harpe-tui/src/activity.rs`, 7/7: formato de segundos/minutos/horas,
  reinicio por estado, por decisión y por salida, poda, `clear_lines` y última
  línea.
- `crates/harpe-tui/tests/inbox.rs` 5/5 más 3 unitarios nuevos de fila, edad y
  orden; `inbox_age.rs` NUEVO, 3/3.
- La lib de `harpe-tui` pasa a 172/172.
- `verify-all` pasa de 134 a 135 targets y queda en verde.

## Verificación (Windows, 2026-12-04)

- PTY real: edades alineadas, tab oculto `sin vista`, detalle con edades antes
  del texto, orden por empate y edad, `r` sin reiniciar, poda al cerrar, 62/80 y
  118 columnas.
- `verify-all` 135/135; `fmt`, `clippy -D warnings` y `build --release` en verde.

## Consecuencias

- Atender primero lo que lleva más tiempo esperando deja de exigir abrir paneles:
  la bandeja muestra edad y actividad en la misma fila.
- La edad es barata y honesta: sale de cambios observados, no de un timer que
  pueda desincronizarse.
- Un tab oculto no inventa texto: la última línea se limpia al dejar de ser el
  activo, y el detalle lo dice.
- Sin persistencia, la edad se reinicia con el mux, como el resto del estado.
- Historial, métricas o filtros por edad serían otra decisión; la última línea de
  un tab oculto exigiría emulador o protocolo.
