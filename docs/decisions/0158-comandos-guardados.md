# 0158 — Comandos guardados (0.4b)

Fecha: 2026-12-05
Estado: implementado; verificado con 149/149

## Contexto

0.4a dejó una terminal real en el navegador. Faltaba el otro pedido del dueño:
**guardar comandos** y reenviarlos sin memorizarlos, al estilo Warp pero sin
construir un shell propio. 0.4b agrega un archivo de comandos por proyecto, una
CLI que lo administra y la posibilidad de enviarlos desde `/terminal` con
confirmación.

La regla del proyecto se mantiene: la web **no escribe archivos** y no ejecuta
nada por su cuenta. El servidor renderiza la plantilla y manda el texto al PTY
por el mismo camino que un tecleo.

## Decisión

1. **`.harpe/commands.json` (`harpe-commands/v1`).** Doc con `schema` y
   `commands[]`; cada comando tiene `id`, `name`, `command`, `description`
   opcional y `variables[]` con `name`, `required` y `default`.
   - Límites: id `[a-z0-9-]{1,32}` único; nombre 1..40; comando 1..500 sin
     caracteres de control; descripción ≤120; ≤8 variables `[a-z0-9_]{1,16}`;
     ≤50 comandos; `contains_secret` sobre id/nombre/comando/descripción.
   - Cada `{placeholder}` debe tener variable declarada y toda variable debe
     usarse. Un `{` sin cerrar o `{{` es error; no se inventan escapes.
   - Sin archivo: lista vacía. Archivo inválido: error legible, lista vacía y
     `commands_error` acotado; el server sigue funcionando.
2. **La CLI es la única escritura.** `harpe commands list|show|add|remove` con
   `--dir`/`--repo`; `add` y `remove` leen el doc, validan, respaldan y escriben
   con `tmp` + `rename`, con el guard del proyecto. No hace falta `--approve`
   porque es una escritura propia del CLI, igual que tareas y skills.
   - `add --id --name --command [--description] [--var nombre[=default]]...`
     rechaza id duplicado y variables incoherentes; `remove` falla si el id no
     existe y no toca el archivo.
3. **La API sólo publica metadatos.** `/api/state` suma
   `commands: [{id,name,description,variables}]` y `commands_error`, **sin** el
   texto del comando. El texto completo sólo aparece en `harpe commands show`.
4. **Render en el servidor.** El cliente manda por el WebSocket
   `{"type":"command","id":"tests","vars":{"filtro":"web"}}`. El server exige
   `--allow-input`, busca el comando, sustituye variables, valida controles y
   manda el texto + `\r` como un `input` más. Sin `--allow-input` cierra con
   `1008 read-only`, igual que un tecleo. Un id inexistente, una variable
   requerida vacía o un valor con control devuelven
   `{"event":"command-error","reason":…}` y **no** cierran el socket.
   - El resultado se corta a 4 KB.
   - No hay shell, no hay `sh -c`, no hay variables anidadas ni expansión:
     lo que se envía es el texto renderizado, y el PTY decide qué hacer con él.
5. **UI.** `/terminal` suma una sección `comandos` en la barra lateral; al
   elegir uno se abre un formulario mínimo con las variables (default
   precargado), un botón `enviar` en dos pasos (`¿enviar a <label>?` y luego el
   envío) y `cancelar` para volver a la lista. Sin `--allow-input`, `enviar`
   aparece deshabilitado. Los errores del servidor se muestran en la banda; el
   estado dice `enviado`. Sin comandos: `sin comandos · creá uno con harpe
   commands add`. La lista se lee al cargar la página; un comando creado después
   aparece al recargar (no hay polling de la lista).
6. **Nada de escritura desde la web.** Editar o borrar comandos desde el
   navegador queda fuera: sumaría otro `--allow-write`, otro guard y otra
   superficie de auth sin necesidad. El archivo es editable a mano y la CLI ya
   es el patrón del proyecto.

## Verificación

- `fmt`, `clippy -D warnings` y `build --release` limpios.
- `tests/commands.rs` 7/7: validación (id, límites, placeholders, variable sin
  usar, secreto), render (required, default, control rechazado), archivo
  inválido, `add` con backup y rechazo de duplicado, `remove`, `list --json` y
  JSON roto que no se toca.
- `tests/serve_ws.rs` 6/6, incluidos un comando real con eco y un
  `command-error` que no cierra; `serve` 11/11, `web` 12/12, lib 257/257.
- `verify-all`: **149/149**.
- En el navegador de Orca, con `cmd.exe` real y un comando
  `echo HOLA-{quien}`: el formulario mostró `quien=WEB`, el primer clic pidió
  confirmación y el segundo ejecutó `echo HOLA-WEB` con su salida; al cambiar la
  variable a `MUNDO` se ejecutó `echo HOLA-MUNDO`. Sin `--allow-input`, el botón
  `enviar` está deshabilitado. `/api/state` publica `saluda` y sus variables pero
  no el texto del comando.

## Límites

- La UI no crea, edita ni borra comandos; sólo lee y envía.
- Los comandos se envían al panel actual, uno por vez, con confirmación.
- Sin variables anidadas, sin expansión de entorno, sin shell y sin pipes
  propios: si el comando necesita un shell, lo invoca el propio comando.
- El texto renderizado está limitado a 4 KB y el archivo a 50 comandos.
- La lista no se refresca sola; recargar la página tras `harpe commands add`.
- No entran las capas flotantes (0.4c), CDP, escritura web ni ejecución sin
  confirmar.
- El escaneo de secretos usa `contains_secret_anywhere`: cubre `key=value` o
  `key: value` en cualquier posición y también el `default` de cada variable. Un
  archivo viejo con un default secreto queda inválido y la web muestra
  `commands: []` con un motivo acotado que no repite el valor.
- El paquete de D2 sigue desactualizado; D1 debe reempaquetar.

La 0.4b deja **38 piezas** y **149 targets**.
