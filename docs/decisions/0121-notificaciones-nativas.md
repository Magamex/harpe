# 0121 — Notificaciones nativas de decisión

Fecha: 2026-12-02
Estado: implementado; verificado y commiteado en `a0512de`

## Contexto

El mux ya detecta el borde en que un panel pasa a «necesita decisión» y lo avisa
con el toast y el historial. Si el operador está en otra ventana, ese aviso no
sirve: el proceso está vivo, pero nadie lo mira. Hacía falta una notificación del
sistema sin agregar un daemon, un archivo ni una dependencia de escritorio.

`notify-rust` y WinRT se descartaron: traen dependencias y plataformas distintas
para algo que el propio terminal ya sabe mostrar. La secuencia OSC 9
(`ESC ] 9 ; texto BEL`) es la vía simple, la escriben los emuladores modernos y
no requiere integración nativa.

## Decisión

1. **OSC 9 al stdout del mux.** `notify.rs` expone `Sink`/`StdoutSink`, que
   escribe los bytes y hace flush; en tests se inyecta un sink en memoria. No hay
   daemon, archivo ni protocolo involucrados.
2. **Soporte por entorno.** `support` reconoce `WT_SESSION` (Windows Terminal),
   `TERM_PROGRAM` `iTerm.app`, `WezTerm` o `vscode`, y `TERM` con `kitty`,
   `wezterm`, `foot` o `ghostty`. Conhost y GNOME no entran: la notificación
   queda apagada para no ensuciar el PTY.
3. **Modos.** `Mode::Auto` decide con el entorno; `Mode::On` fuerza el envío;
   `Mode::Off` nunca envía. El CLI gana `--notify` y `--no-notify`, excluyentes;
   `--plain` gana a ambos y ni siquiera construye el notifier.
4. **Disparador y anti-ruido.** Se toma el lote fresco de
   `DecisionNotices::observe_visible`, y sólo se notifica si el terminal no tiene
   foco. Un lote produce una notificación: la etiqueta y el id corto del aviso
   más antiguo, con ` +N` si hay más. El cooldown es de 2 s; los bordes que
   llegan dentro de la ventana se descartan. El drenaje ocurre después de
   `terminal.draw`, nunca dentro del cierre de dibujo, para no mezclar la
   secuencia con el frame.
5. **Saneado.** `clean` aplana controles y runs de espacios sin truncar;
   `sanitize` aplica además el tope de 80 caracteres con `…`. `escape` sólo
   devuelve bytes si el texto no quedó vacío. El toast de decisión y
   `DecisionNotice` pasan la etiqueta por `clean`, así que un control o una
   secuencia incrustada no puede cerrar ni abrir el OSC.
6. **Eco en el historial.** Cuando la notificación se envía, se registra con
   `push_from("mux", texto)` en el historial de `0108`; no se convierte en toast
   ni se duplica el aviso visible.
7. **Desviación de runtime.** En debug, el futuro del mux desbordaba la pila del
   hilo principal de 1 MB al sumar el estado del notifier, incluso en
   `--version`. `main` ahora crea un hilo de 16 MB que construye el runtime tokio
   multi-hilo (`worker_threads = 4`) y ejecuta la CLI. No cambia el
   comportamiento: `--version` en debug y release, `server serve`/`shutdown`,
   `agents` y `mux` en debug terminan con sus códigos de siempre y el apagado
   sigue intacto.

## Alcance explícito

- No se agrega una notificación de escritorio nativa ni una dependencia de
  plataforma.
- No se notifica desde `harpe agents`; esta pieza es del mux.
- No hay configuración persistente, historial propio ni notificación por panel:
  el modo vive en la invocación.
- No se toca el daemon, el protocolo ni el formato de ningún archivo.
- El CHANGELOG no cambia a propósito: `0.1.0` ya está publicado y el script de
  paquete exige su encabezado como primero.
- La notificación del sistema operativo no se verificó a mano (esta terminal no
  la muestra); sí el eco, el frame y la secuencia capturada.

## Tests

- `crates/harpe-tui/tests/notify.rs` NUEVO, 9 contratos: `escape` OSC 9 y texto
  vacío; `clean` de etiquetas antes del toast; `sanitize` de controles y
  espacios; tope de 80 con `…`; una etiqueta no cierra ni abre la secuencia;
  `support` sólo con terminales conocidos; `Off` no envía y `On` fuerza; un lote
  manda una notificación con el más antiguo y `+N`; foco y cooldown.
- `crates/harpe-tui/tests/decision_notices.rs` sigue en 8/8: borde único,
  sesión fuera del mux, decisión por archivo, panel muerto, orden estable,
  texto acotado, foco entre tabs y `g` sin comerse una `g` normal.
- `verify-all` pasa de 111 a 112 targets y queda en verde.

## Verificación (Windows, 2026-12-02)

- PTY real con el frame limpio: el toast de decisión se sigue viendo y el
  historial recibe el eco `harpe: <etiqueta> (<id8>) necesita decisión`, sin
  romper el dibujo.
- La secuencia OSC se capturó en el texto del historial; con el terminal
  enfocado no se envía y con foco perdido se envía una vez por lote.
- `harpe --version` y `-V` en debug y release: exit 0 y `harpe 0.1.0`.
  `server serve`/`shutdown`, `agents` y `mux` en debug: exit codes y apagado
  intactos, sin desbordar la pila.
- `notify` 9/9, `decision_notices` 8/8, `verify-all` 112/112.
- La notificación del sistema operativo no se pudo confirmar visualmente: la
  terminal usada no la muestra. Queda como límite de la verificación, no del
  contrato.

## Consecuencias

- Un panel bloqueado puede avisar fuera del mux sin agregar procesos ni
  dependencias de escritorio.
- El soporte es explícito por entorno: terminales no reconocidos no reciben
  secuencias inútiles, y `--notify` permite forzarlo.
- El anti-ruido queda en dos bordes: foco y cooldown; un lote no inunda al
  operador.
- El saneado comparte camino con el toast, así que cualquier etiqueta llega
  limpia a las dos superficies.
- El hilo de 16 MB deja margen a futuros estados grandes del mux, a costa de
  reservar más pila en el arranque de la CLI.
- La verificación visual del toast del SO queda pendiente para una máquina con
  terminal compatible.
