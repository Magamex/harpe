# 0131 — Mensajes multilínea con bracketed paste

Fecha: 2026-12-03
Estado: implementado; verificado y commiteado en `c03560c`

## Contexto

`0128` dejó la cola de un mensaje por panel con un editor de una línea y `0130`
la difusión al fan con el mismo formato. Un prompt real suele tener varias
líneas, y pegarlo como texto plano con `Enter` haría que el panel lo enviara
como varias entradas separadas. `0042` ya había fijado que el pegado se trata
como pegado y no como teclas.

La pieza debía permitir borradores multilínea sin tocar el envío de una línea y
sin activar bracketed paste en la terminal exterior: el pegamento es del panel,
no del emulador que envuelve a Harpe.

## Decisión

1. **Editores compartidos:** `message.rs` define
   `Editor { text, cursor, scroll, warning }`, usado por `Prefijo+i` (cola) y
   `Prefijo+B` (difusión).
   `Prefijo+P` sigue siendo paste-only y no cambia. `Enter` inserta un salto,
   `F2` envía/encola y `Ctrl+Enter` es alias si el modificador llega; `Esc`
   cierra. Flechas, `Home`/`End`, `Backspace` y `Delete` mueven y editan; la
   ventana muestra 6 líneas con scroll vertical y recorte por línea; el pie dice
   `1.234/2.000 · 12/40 líneas · F2 enviar`.
2. **Límites:** 2.000 caracteres y 40 líneas. Se permite `\n`; se rechazan `\r`,
   `\t`, `ESC` y demás controles. Al llegar al tope el editor no acepta más
   caracteres (no trunca al enviar). El pegado sí se recorta con el aviso
   `pegado recortado a 2.000 caracteres / 40 líneas`. Al enviar se recortan los
   saltos finales y se conservan las líneas vacías intermedias.
3. **`queue.rs` multilínea:** `validate` acepta `\n` y rechaza el resto de
   controles; se suman `normalize_paste` (`\r\n` a `\n`, capa y aviso),
   `preview` (primera línea más `(+N líneas)`) y `paste_bytes(text)`, que arma
   `ESC[200~` + texto + `ESC[201~` + `\r`, con el Enter fuera del bloque.
   `decide(..., supports_paste)` devuelve `Drain::Unsupported` cuando el mensaje
   es multilínea y el panel ya no soporta pegado.
4. **Envío según el panel:** si el panel declara `modes.bracketed_paste` (2004)
   se usa `paste_bytes` también para una línea; si no, una línea se manda como
   antes (texto más Enter) y un multilínea se rechaza **al encolar** con
   `el panel no acepta pegado`. Al drenar se revalida el modo: un multilínea que
   dejó de soportarlo se descarta con
   `cola descartada: <label> dejó de aceptar pegado`; una línea cae al camino
   tipeado. `sent_in_idle` sigue evitando el doble envío.
5. **Difusión:** `FanTarget` suma `supports_paste`. El preflight sigue siendo
   todo-o-nada: si el texto es multilínea y algún destino no soporta, rechaza
   todo con `difundir: <label> no acepta pegado`. Una línea sigue como `0130`.
6. **Terminador no inyectable:** como `ESC` está prohibido en el texto,
   `ESC[201~` no puede aparecer dentro del mensaje; un `[201~` literal no agrega
   ningún escape. Los tests comparan los bytes exactos.
7. **Pegado de Orca:** `CtEvent::Paste` entra al editor conservando `\n`
   (normaliza `\r\n`), descarta otros controles, recorta con aviso y no se
   reenvía al panel. No se activa `EnableBracketedPaste` en la terminal exterior;
   los brazos de `Event::Paste` no se tocan.

## Alcance explícito

- Una tecla operativa nueva en el editor (`F2`); sin `--json`, dependencias,
  daemon, protocolo, emulador ni modelo nuevos.
- Sin adjuntos, imágenes, plantillas ni texto distinto por destinatario.
- Sin persistencia, historial, programación ni reintentos.
- Sin envío inmediato: el steer sigue siendo por panel, con su confirmación.
- `P` no cambia y `Enter` no envía.
- No se activa bracketed paste en la terminal exterior: sólo se habla el
  protocolo 2004 con el panel que ya lo declara.

## Tests

- `queue` unitarios 13/13: los 6 previos más validación multilínea, `paste_bytes`
  exacto, `preview`, `normalize_paste`, `Unsupported` y los topes.
- `message` 4/4: edición, `Enter`/`F2`, scroll de 6 líneas y pegado recortado.
- `broadcast` 7/7 y `multiline` 5/5; `queue` de integración 6/6; lib de
  `harpe-tui` 88/88; `keys_cli` 3/3.
- `verify-all` pasa de 120 a 121 targets y queda en verde.

## Verificación (Windows, 2026-12-03)

- PTY real con OpenCode (que declara 2004): tres líneas llegaron en un solo
  prompt con `F2`; `Enter` sólo agregó una línea.
- `cmd.exe` sin 2004: rechazó el multilínea y aceptó una línea tipeada.
- `B` mixto: rechazó el multilínea por todo-o-nada y difundió una línea.
- `Ctrl+Enter` no se pudo entregar por el transporte; el alias quedó cubierto
  por test.
- Pegado de Orca: `Paste` conserva `\n`, descarta controles y no se reenvía.
- `verify-all` 121/121; `fmt`, `clippy -D warnings` y `build --release` en verde.

## Consecuencias

- Un prompt multilínea se escribe y se envía como un solo bloque, sin que el
  panel lo interprete como varias entradas.
- El envío sigue siendo explícito: `Enter` edita, `F2` envía, y una línea en un
  panel sin 2004 conserva el camino tipeado de siempre.
- La revalidación al drenar evita que un panel que perdió el modo reciba un
  bloque roto; el descarte es visible.
- La difusión mantiene el todo-o-nada también para el modo de pegado.
- El terminador queda fuera del alcance del texto y el pegado de Orca no depende
  de activar el protocolo en la terminal exterior.
