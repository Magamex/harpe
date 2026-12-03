# 0130 — Difusión al fan

Fecha: 2026-12-03
Estado: implementado; verificado y commiteado en `aad1b4a`

## Contexto

`0123` creó el fan-out, `0126` la comparación visual y `0128` la cola de mensajes
por panel. Escribir el mismo mensaje a cada hermano del fan seguía siendo abrir
la cola de cada uno y repetirlo; con dos o tres paneles, el texto y el momento se
desincronizan.

El refactor `c64ff51` extrajo `fan::targets`: enumera los paneles del tab fan sin
ejecutar git. Esa lista también servirá a una futura bandeja de entrada.

## Decisión

1. **Entrada y gate:** `Prefijo+B` sólo en un tab `fan-<hash8>` con 2 o más
   paneles y sin picker, ayuda, copia, historial, búsqueda, diff, comparar ni cola
   abiertos. Fuera avisa `difundir: este tab no es un fan`; un fan de uno,
   `difundir: el fan necesita 2 o más paneles`.
2. **Destinatarios:** `fan::targets(tree, infos, tokens)` devuelve
   `FanTarget { id, label, problem }`. La etiqueta es `fanN` por el sufijo del
   worktree o `<label> <id8>`; un panel ausente o muerto da `sin panel` y una
   delegada sin token, `sin token`. En un tab fan, un panel muerto sin worktree
   usa `fan<posición>` sin chocar con etiquetas vivas, para que el rechazo diga
   `fan2` y no un id duplicado.
3. **Preflight todo-o-nada:** `broadcast.rs` es puro
   (`Broadcast { Queued { text, ids }, Rejected(String) }` y
   `plan(targets, queues, text)`). Exige 2 o
   más destinos, valida el texto una vez con `queue::validate` (no vacío, ≤500,
   sin controles, con recorte) y rechaza TODO si alguna etiqueta trae `problem` o
   si alguna cola está llena; no toca ninguna cola. Los ids van en el orden del
   tab.
4. **`queue::validate` se extrajo** y `enqueue` la reutiliza: los topes y las
   reglas son los mismos y los tests de `queue` no cambian.
5. **Overlay:** lista de destinatarios (`fan1 · disponible`,
   `fan2 · sin token`, etc.), editor `Mensaje: … N/500` y `Enter` que abre la
   confirmación `difundir a N paneles (fan1, fan2)? y/N`. `y` encola en todas,
   cierra y avisa `difundido a N paneles: <primeros 40>`; `n`/`Esc` cancela y
   conserva el texto; `Esc` cierra. Si `plan` rechaza, muestra el motivo y no
   toca colas. Con 500 caracteres el editor conserva `500/500` y recorta por la
   izquierda con `…`.
6. **Pegado seguro:** un `Paste` con el overlay de difusión abierto entra al
   editor (controles a espacio, tope 500) y no se reenvía al panel; con la
   confirmación pendiente se ignora. `P` sigue siendo paste-only y no cambia.
7. **Drenaje de todos los paneles:** el broadcast sólo encola; no hay envío
   inmediato. Cada cola drena con la regla de `0128`, y el drenaje se corrigió
   para recorrer todos los paneles adjuntos del tab activo, no sólo el enfocado.
   Un tab oculto no tiene paneles adjuntos y espera a volver. Sigue siendo un
   mensaje por transición `Working → Done` por panel, sin doble envío.
8. **Sin efectos colaterales:** no cambia foco, tab activo ni orden de paneles;
   cada título muestra `· N en cola`.

## Alcance explícito

- Una tecla nueva (`B`); sin `--json`, dependencias, daemon, protocolo ni modelo
  nuevos.
- Sólo el fan actual: ni otros tabs ni todas las sesiones.
- Sin texto distinto por panel, exclusiones, plantillas ni variables.
- Sin steer ni envío inmediato desde el broadcast.
- Sin multilínea (eso es `0131`), persistencia, historial ni programación.
- `P` no cambia.

## Tests

- `crates/harpe-tui/src/broadcast.rs`, unitarios 6/6: FIFO de ids, `problem`
  rechaza todo, cola llena rechaza todo, texto inválido y el tope de 500,
  etiquetas, y `sin panel`/`sin token` sin git.
- `crates/harpe-tui/tests/broadcast.rs` NUEVO, 5/5: el mismo texto llega una vez,
  un panel cerrado rechaza sin tocar al otro, cola llena, texto inválido y
  foco/tab/orden inmóviles.
- `queue` sigue en 6/6 y `keys_cli` en 3/3 con `B difundir`.
- `verify-all` pasa de 119 a 120 targets y queda en verde.

## Verificación (Windows, 2026-12-03)

- PTY real: `B` más `y` a dos paneles vivos con una sola entrega por panel y el
  foco intacto; `n` cancela; el pegado no se filtra; un panel cerrado se etiqueta
  `fan2` y rechaza todo el lote; 80 y 118 columnas estables.
- `verify-all` 120/120; `fmt`, `clippy -D warnings` y `build --release` en verde.

## Consecuencias

- Mandar la misma instrucción a todo el fan deja de ser copiar y pegar por
  panel: una confirmación encola el mismo texto en todos.
- El todo-o-nada evita fan-out a medias: si un hermano no está disponible o su
  cola está llena, no se encola nada.
- El drenaje de todos los paneles adjuntos hace que el mensaje llegue a cada
  hermano en su propia transición, sin depender de cuál tenga el foco.
- `fan::targets` separa destinatarios de contenido y queda listo para la bandeja
  de entrada (`0132`).
- El broadcast no envía ni cambia el estado del mux: la cola de `0128` sigue
  siendo la que decide cuándo sale cada mensaje.
