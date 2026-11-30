# 0059 — Copia en la barra lateral de agentes

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `ff93863`

## Contexto

`harpe agents` muestra el id, el comando, el estado y la evidencia derivada de
la fila seleccionada, pero no ofrecía forma de llevar ese texto a otro panel.
El mux y el visor ya comparten el helper de portapapeles de `harpe-client`
(`0052`, `0056`); la barra lateral es la única vista interactiva que aún no lo
usa. Copiar el id permite pegarlo en `harpe server attach` o `session.close`, y
copiar el detalle permite entregar el estado completo sin transcribirlo.

## Decisión

1. **Dos teclas, sin modales.** Con la fila seleccionada, `y` copia el id y `c`
   copia el detalle. La tabla pura `agents_copy_action` vive en
   `harpe-client::help`, junto a la ayuda: mayúsculas también funcionan, los
   modificadores y los key-release se ignoran y `Enter` sigue adjuntando.
2. **El detalle es el mismo que se ve.** `AgentDashboard::clipboard(false)` y
   `clipboard(true)` derivan el payload de la fila actual; el detalle incluye
   `id`, `command`, `state`, `flujo`, `paso`, `revisión`, `anotaciones`,
   `delegación`, `resources`, `pid`, `needs decision`, `scrollback`, `alive` y,
   cuando están presentes, las líneas de perfil. No se añade nota, token,
   secreto ni contenido del PTY.
3. **Acotado y sin inyección.** `agents_row_clipboard` limita el payload a 512
   caracteres en fronteras de carácter y elimina `ESC` y otros controles,
   conservando sólo saltos de línea para el detalle. Así un id o un comando
   con secuencias de terminal no puede convertirse en texto ejecutable al
   pegarlo en un shell. Las rutas del command se mantienen porque son dado ya
   visible en el panel, no una instrucción nueva.
4. **Aviso en el frame.** Tras copiar se muestra una línea acotada abajo a la
   derecha (`copiado id · N bytes` o `copiado detalle · N bytes`; en error,
   `portapapeles: ...` con 80 caracteres). El aviso se limpia al mover la
   selección, cerrar la ayuda o copiar de nuevo. La ayuda de agentes y
   `harpe keys` nombran `y` y `c` desde la misma tabla, así que no pueden
   divergir.
5. **Reutilización estricta.** El portapapeles es el `write_clipboard` ya usado
   por mux y visor: sin dependencias nuevas, sin archivos nuevos en el repo,
   sin daemon, protocolo, hooks, configuración global ni llamada a modelo.
   Con la ayuda abierta, la primera tecla la cierra y no llega al portapapeles.

## Alcance explícito

- La copia no crea ni cierra sesiones, no adjunta y no cambia el estado del
  detector. `q`/`Esc` siguen saliendo y `Enter` sigue adjuntando.
- El aviso es una línea de texto, no un modal: no consume teclas ni bloquea
  el ratón.
- `y`/`c` no tienen equivalente con prefijo en el mux ni en el visor: cada
  vista conserva sus propias teclas.

## Tests

- `crates/harpe-tui/tests/agents_copy.rs`: 4 contratos — tabla de teclas
  (mayúsculas, modificadores, releases, Enter); id y detalle de la fila
  seleccionada con todas sus secciones; limpieza de `ESC` y tope de 512
  caracteres; ausencia de payload sin selección.
- `agents_help.rs` y `keys_cli.rs` comprueban que la ayuda y el volcado
  mencionan las teclas nuevas.
- `verify-all.ps1`: `OK targets: 100`, `Failed targets: 0`. `fmt --check`,
  `clippy -D warnings` y `build --release` en verde.

## Verificación (Windows, 2026-11-30)

- Tests primero: el contrato nuevo falló antes de la implementación con
  `unresolved import harpe_client::help::copy_action`; se corrigió el nombre al
  exportar `agents_copy_action` y se amplió el detalle para que el payload
  contuviera exactamente las secciones visibles.
- PTY real (`target/agents-copy-run.ps1`) con un daemon privado y una sesión
  `cmd.exe`: la barra mostró la fila y el detalle completo; `y` puso el id en
  el portapapeles del sistema y mostró `copiado id · 36 bytes`; `c` dejó las
  16 líneas del detalle en el portapapeles (465 caracteres) y mostró
  `copiado detalle · 478 bytes`.
- Con la ayuda abierta, `y` la cerró sin cambiar el portapapeles (`SIN_COPIAR`
  permaneció); la siguiente `y` sí copió. `q` cerró la vista con `EXIT=0`. El
  daemon privado y las dos terminales de verificación quedaron cerrados.

## Consecuencias

- `harpe-client::help` pasa a ser dueño también de la tabla de copia de la
  barra lateral: la ayuda, `harpe keys` y el bucle comparten una sola fuente.
- Cualquier cambio futuro en el detalle de `harpe agents` debe reflejarse en
  `AgentDashboard::clipboard(true)` para que lo copiado siga siendo lo visto.
- El tope de 512 caracteres puede recortar el detalle en paneles con rutas
  largas; se eligió el recorte antes que crecer sin límite.
