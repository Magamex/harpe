# 0195 — Reabrir sesiones guardadas tras reiniciar el daemon

Fecha: 2026-12-13
Estado: implementado; commiteado en `66ebc67` + `f813e2f` + `3b8225a` + `cf0bfcd` + `1ddea4d`

Base: `f018276` (0.31.0 publicada).

## Contexto

El mux ya persistía su geometría: `Prefijo+s` escribe `mux-layout.json`
(`harpe-mux-layout/v1`) y `mux-ratios.json` (`harpe-mux-ratios/v1`), y
`--restore-layout` los recupera al arrancar. Pero el layout guarda ids, nombres,
foco, layout y ratios: no el `cwd` ni el comando. Las sesiones viven sólo en
memoria del daemon, así que después de un reinicio no había con qué reabrir nada:
el layout apuntaba a ids que ya no existían y los omitía con aviso.

La pieza que faltaba es un registro chico de “qué ejecutar y dónde”, separado de
la geometría de la UI y con una acción explícita para volver a lanzarlo.

## Decisión

### 1. Sidecar propio, no un schema v2 del layout

`layout_store` y `ratios_store` usan `deny_unknown_fields` y exigen su schema
exacto. Agregar campos al layout habría roto a los lectores viejos (el archivo
deja de deserializar) y habría mezclado dos ciclos de vida distintos: la
geometría de la UI y los datos para lanzar un proceso. Por eso va un archivo
aparte, `mux-last.json` (`harpe-mux-last/v1`), en el mismo perfil, con su propio
schema y su propio fallo: si el sidecar falla, el layout ya guardado se conserva.

### 2. Qué se guarda y qué no

Una entrada es `id`, `title` opcional, `cwd`, `command` y `saved_at`. Se capturan
las sesiones **humanas vivas**: `alive`, no delegadas y con comando. El árbol
manda el orden y después entran las demás sesiones vivas que conozca el daemon;
los ids no se repiten. Se saltean sin contar las delegadas, las cerradas y las
sin comando: nunca fueron candidatas.

No se guarda nada más: ni tokens, ni notas, ni contenido de pantalla, ni
variables de entorno, ni el estado del agente. El `cwd` se guarda canónico y
absoluto, para que el mux y la web validen el mismo directorio en el que van a
lanzar, sin depender de su propio `cwd`.

### 3. Topes y descartes

`MAX_ENTRIES = 50`, `MAX_BYTES = 64 KiB`, 16 argumentos de 200 bytes, título de
120 caracteres y `cwd` de 1024 bytes. El tope de archivo se mide sobre el JSON
pretty-printed con su salto final, que es exactamente lo que se va a escribir: si
la entrada nueva hace pasar el tope, se saca y cuenta como omitida. Al cargar se
aplican los mismos topes y se sanean los títulos, porque el archivo se puede
editar a mano.

Lo que no entra no falla el guardado: se omite y el aviso cuenta `N sin guardar`.
La alternativa —negarse a guardar todo— dejaba al operador sin layout por una
sesión rara. El costo es que el conteo no dice cuáles quedaron afuera.

### 4. Escritura sólo en `Prefijo+s`

El sidecar se escribe en el mismo bloque que layout y ratios, después del `y/N`
de siempre, con el guard y un backup, y publica con temporal + rename. No se
escribe en cada creación o cierre de sesión: guardar es un gesto deliberado y una
sesión nueva no debe persistirse sin que el operador lo pida.

Los tres guardados son independientes: si ratios o sidecar fallan, el layout
queda escrito y el aviso dice qué mitad falló (`layout guardado; ratios no: …;
reabrir no: …`). `serve` nunca escribe el perfil: sólo lee el sidecar.

### 5. Reabrir es explícito y la sesión es nueva

No hay respawn automático al reiniciar el daemon: volver a lanzar comandos sin que
nadie lo pida es una sorpresa cara (agentes, scripts, deploys a medio hacer).
Reabrir es una acción del operador: `Prefijo+o` o `reabrir sesión` en la paleta en
el mux, y el bloque `reabrir` en la home.

La sesión que nace es nueva: id nuevo, `Unknown`, `needs_decision = false`,
`declared = null` y sin scrollback. Sólo hereda comando, `cwd` y título. Copiar
estado, evidencia o pantalla sería mentir sobre un proceso que no corrió.

### 6. El request lleva sólo el id y el cuerpo es cerrado

La web manda `{kind:"reopen", entry:"<id>"}`. El comando y el `cwd` salen del
sidecar del servidor, nunca del navegador. El parser de `SessionKind` acepta
`entry` sólo para `kind:"reopen"`; `command`, `cwd`, `path` o un campo desconocido
responden 400, una entrada inexistente 404 y un `cwd` inválido 400. La lista
`GET /api/reopen` es de sólo lectura y no necesita `--allow-start`; crear sí.

### 7. El `cwd` se valida contra proyectos creables

`reopen_ready` exige que el `cwd` exista, sea directorio y caiga dentro de un
proyecto con fuente `project` o `dir` (los declarados con `--project`/`--dir`). Un
proyecto que sólo conoce una sesión viva (`session:<id8>`) no es target de
creación. Devuelve el directorio canónico ya validado y ése es el que se pasa a
`session.create`: una ruta relativa del sidecar se resuelve contra el `serve` y
nunca decide el daemon.

### 8. `cwd` sin prefijo verbatim en Windows

`canonicalize` en Windows devuelve `\\?\D:\…`; `cmd.exe` lo rechaza como working
directory y el hijo arranca en `C:\Windows`. El sidecar guarda y pasa la forma
normal (`share_path`), y al cargar se normalizan los sidecars viejos con `\\?\`.
En Unix no cambia nada.

### 9. Lo que no cambia

`mux-layout/v1`, `mux-ratios/v1`, el daemon y `PROTOCOL` (sigue en 1). Los flags
de `serve` tampoco: `--allow-start` ya gatea crear sesiones. `--restore-layout`
sigue opt-in y su contrato no se toca: restaura geometría y omite sesiones
muertas; no reabre nada.

## Alcance

- Un sidecar, una acción en el mux, un bloque en la home y dos rutas de `serve`
  (`GET /api/reopen`, `POST /api/sessions` con `kind:"reopen"`).
- El mux abre en un tab nuevo; la home agrega el tab igual que una sesión creada
  a mano.
- Fuera de alcance: reabrir delegadas, restaurar scrollback o estado del agente,
  respawn automático, historial de sesiones y elegir otro `cwd` o comando desde
  la web.

## Tests y verificación (Windows, 2026-12-13)

- `mux_last`: round trip con `cwd` canónico y sin prefijo verbatim, orden del
  árbol, sin duplicados y sin delegadas; topes de entradas, argumentos y `cwd`;
  saneo de un título editado a mano; archivo inválido o ausente como “sin
  entradas”.
- `mux_run`: `Prefijo+s` escribe layout, ratios y sidecar, y el aviso cuenta lo
  guardado.
- `serve`: la lista pide token y tolera un sidecar roto; `command`, `cwd`, `path`
  y los campos desconocidos dan 400; entrada desconocida 404; `cwd` fuera de
  proyecto 400; la sesión nueva queda `Unknown`, sin decisión ni declaración; el
  hijo arranca en el `cwd` guardado (también con un `cwd` relativo en el
  sidecar); `serve` no reescribe el sidecar.
- `home_ui`: el bloque lista título, `cwd` y comando; sin `--allow-start` el botón
  está deshabilitado; el clic abre el tab; a 390 px la fila entra; un `cwd`
  perdido se ve deshabilitado con su motivo.

## Consecuencias

- Después de un reinicio, el operador puede recuperar sus sesiones humanas con un
  gesto, sin volver a escribir comandos ni rutas.
- El layout sigue siendo geometría pura y los clientes viejos lo siguen leyendo;
  el sidecar se puede ignorar o borrar sin romper nada.
- `serve` mantiene su contrato de sólo lectura sobre el perfil y la web no puede
  inventar un comando ni un directorio.

## Límites

- **El sidecar es una foto.** Sólo se actualiza al guardar; una sesión creada
  después no aparece hasta el próximo `s`. Reabrir no consume la entrada: se
  puede repetir y crear varias sesiones desde la misma fila.
- **Delegadas fuera.** No se capturan ni se pueden reabrir. Con un daemon viejo
  que no informa `delegated`, un panel delegado podría guardarse: el límite es
  un daemon de la misma versión.
- **El comando es el `argv` del usuario.** No hay expansión de shell ni de
  variables; si el comando dependía del entorno del momento, se reabre con el de
  ahora.
- **Un `cwd` que ya no existe.** Al guardar no se escribe y cuenta en `N sin
  guardar`; si se borra después, la entrada queda deshabilitada y no se reabre.
- **Los topes recortan.** Con muchas sesiones o comandos largos, lo que no entra
  se omite y sólo se informa el total.
- **Sin respawn automático.** Un daemon que reinicia no vuelve a lanzar nada
  solo: hay que reabrir.
