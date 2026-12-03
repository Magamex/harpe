# 0132 — Bandeja de entrada

Fecha: 2026-12-03
Estado: implementado; verificado y commiteado en `60652e0`

## Contexto

`harpe agents` es la vista completa de sesiones y el toast avisa de una decisión
en el momento, pero el mux no tenía una lista de lo que está esperando: permisos
pedidos, errores, mensajes en cola o paneles cerrados con trabajo pendiente. Con
varios tabs y workspaces, encontrar el panel que requiere atención obliga a
recorrerlos.

La bandeja debía ser una vista derivada y de sólo lectura, con un salto al panel
y sin duplicar `agents` ni el historial de avisos.

## Decisión

1. **Colector puro:** `inbox.rs` define
   `InboxRow { id, label, place, reasons }`,
   `Reason { Permission, Error, Queued { count, waiting }, Closed }`, y
   `collect(tree, infos, steps, queues)`, `visible`, `footer` y `reason_text`.
   Recorre todos los workspaces y tabs, también los ocultos, una fila por panel,
   sin IO ni git.
2. **Motivos y prioridad.** `Permission` si `needs_decision` o el paso es
   `Decide`; `Error` si `state == "Error"`; `Queued` si la cola no está vacía
   (`waiting` cuando `state != "Done"`); `Closed` si `state == "Closed"` y la
   sesión es delegada o tiene cola. Un `Closed` humano sin cola no entra. El
   orden es permiso → error → cola → cerrado, con desempate estable por
   workspace, tab, posición e id.
3. **Dedupe por panel:** un panel con permiso y cola aparece en UNA fila
   (`permiso · N en cola`). No se usan avisos viejos: se filtra por la condición
   actual de la sesión y de la cola.
4. **Entrada y gate:** `Prefijo+I` desde cualquier tab o workspace, sólo sin
   picker, ayuda, copia, historial, búsqueda, diff, comparar, cola, difusión ni
   rename abiertos. Título `Bandeja · N pendientes`.
5. **UI:** fila
   `permiso · opencode 3f9a1c02 · workspace1/fan-1a2b3c4d`, donde `place` es
   `workspace/tab` y la etiqueta es la del agente más el id corto. `j`/`k` o
   flechas mueven, `Enter` salta, `r` refresca y `Esc`/`q` cierra. Se muestran
   como máximo 12 filas con `+N más` al pie; sin pendientes, `nada pendiente`.
   Sin scroll horizontal: lo que no entra se recorta con `…`.
6. **Salto:** cierra la bandeja y usa `tree.focus_session(id)` más
   `reattach_active(...)`, el mismo camino que `g`. Antes verifica `infos`,
   `alive`, `attachable` y `locate_session`; si no puede, avisa
   `no se puede saltar: sin panel`, `sesión cerrada` o `sin token`, y la bandeja
   queda abierta. No llama a `session.list` ni adjunta a mano.
7. **Ayuda y refresco:** `I` entra en `mux_help_lines` y en
   `harpe keys --view mux` (`… · I bandeja`); la ayuda se reacomodó para no pasar
   el ancho. Sin polling propio: colecta al abrir y con `r`; sin persistencia de
   vistos. `g` sigue igual y `harpe agents` es la vista completa.

## Alcance explícito

- Una tecla nueva (`I`); sin `--json`, dependencias, daemon ni protocolo nuevos.
- Sólo lectura y salto: no cierra, retira, responde, borra ni marca leído.
- Sin sesiones que no tengan panel en el mux; para eso está `harpe agents`.
- Sin filtros ni búsqueda, sin persistencia y sin polling.
- No se tocan `notices.rs`, `queue.rs` ni `fan.rs`.
- `g` conserva su comportamiento y la bandeja no lo reemplaza.

## Tests

- `crates/harpe-tui/src/inbox.rs`, unitarios 6/6: dedupe permiso más aviso, aviso
  viejo que no entra, error y `Working`, `Closed` humano/delegado/con cola,
  prioridad y orden estable, `waiting` y una sesión sin panel.
- `crates/harpe-tui/tests/inbox.rs` NUEVO, 5/5: 3 tabs y 4 paneles con uno oculto,
  tope de 20 a 12 más `+8`, `locate_session`, cola en `Done`/`Working` y vacío.
- La lib de `harpe-tui` pasa a 94/94 y `keys_cli` sigue en 3/3.
- `verify-all` pasa de 121 a 122 targets y queda en verde.

## Verificación (Windows, 2026-12-03)

- PTY real: bandeja vacía; una cola en un tab oculto muestra
  `1 en cola (espera)`; `Enter` salta al tab oculto y deja foco y adjunto; cierre
  con `Esc`/`q`.
- Permiso y `Closed` no se pudieron reproducir en PTY; quedan cubiertos por los
  tests y el código.
- `verify-all` 122/122; `fmt`, `clippy -D warnings` y `build --release` en verde.

## Consecuencias

- El mux gana una vista de lo pendiente sin abandonar la sesión ni recorrer tabs:
  permiso, error, cola y cerrado en una sola lista priorizada.
- El dedupe por panel evita filas contradictorias y la prioridad deja primero lo
  que bloquea a una persona.
- El salto reutiliza el camino de `g`, así que respeta tokens, paneles ocultos y
  el adjunto existente; una bandeja no navegable se informa en vez de fallar.
- La bandeja es una foto: refrescar es explícito y no hay estado de leído.
- `harpe agents` sigue siendo la vista completa y `g` la navegación por avisos;
  cada una conserva su lugar.
