# 0194 — Estado declarado por el agente (`OSC 7501`)

Fecha: 2026-12-12
Estado: implementado; commiteado en `7a5e80e` + `df66a28` + `dc5e030`

Base: `421e0ce` (0.30.0 publicada).

## Contexto

Hasta 0.30 el estado de un panel salía de dos fuentes: los eventos del plugin de
OpenCode y la heurística de pantalla. Un agente sin plugin, o con un flujo que no
imprime los patrones que la heurística conoce, queda en `Unknown`, `Working` o
`Done` por lo que se ve, no por lo que el programa sabe.

El programa sí sabe cuándo espera un permiso, cuándo terminó o cuándo está
bloqueado. Faltaba un canal para que lo diga por su propia salida estándar, sin
instalar nada y sin tocar el protocolo del daemon.

## Decisión

### 1. Gramática

`ESC ] 7501 ; body ST`, con `ST` = `ESC \` o `BEL` (los dos terminadores que
acepta `vte`). El cuerpo va en pares `clave=valor` separados por `:`; también se
acepta `;`, para que un shell que copia la prosa del spec funcione. Reglas
cerradas:

- `state` es obligatorio y sólo vale `idle`, `working`, `done`, `blocked`,
  `error`; `state=clear` borra la declaración. Un estado desconocido descarta el
  reporte entero.
- `kind` vale `permission`, `question`, `auth` o cualquier otra cosa (`other`).
  **Sólo cuenta junto a `blocked`**; en otro estado se ignora, no es un error.
- `msg` y `title` van en base64. Por eso `;`, `=` o acentos no pueden romper el
  parser. El padding es opcional, el resultado tiene que ser UTF-8 y sin
  controles; el texto vacío es “sin texto”. Se recorta a 120 caracteres con `…`.
  `title` se valida igual que `msg`, pero este slice no lo muestra.
- Un par sin `=`, una clave repetida (incluido `state`) o un `id=` descartan el
  reporte: un sub-registro no puede pisar el registro raíz. `app` y `progress`
  se ignoran en este slice.
- El cuerpo se topa a 4096 bytes; pasado el tope, la secuencia se aborta y no
  declara nada.
- Un reporte abortado no llega al emulador: si se corta a mitad, no se ve en
  pantalla. Los bytes que no son un `OSC 7501` completo siguen su camino normal.

### 2. Estados y kinds

`idle` y `done` se muestran como `Done`; `working` como `Working`; `blocked` como
`Blocked`; `error` como `Error`. `clear` no es un estado: borra el registro y
devuelve la sesión a la fuente que siga (plugin o heurística).

### 3. Detección de soporte

`OSC 7501;?` pregunta si el terminal entiende el protocolo. `harpe` responde en
el PTY con el mismo `OSC 7501` y la lista fija
`states=idle,working,done,blocked,error:kinds=permission,question,auth`. La
respuesta es fija y una sola por consulta; el scanner tolera que la consulta
llegue partida entre chunks. La forma elegida tiene una ventaja: si el programa
repite la respuesta, el cuerpo empieza con `?` y no es exactamente `?`, así que
se descarta y no se dispara otra consulta.

### 4. Precedencia: `plugin > declarado > heurística`

El plugin gana porque observa un hecho: el agente está parado en un prompt de
permiso. Ocultarlo con una declaración (aun con una declaración `working`
optimista o atrasada) sería mentir sobre una decisión pendiente. El declarado
sigue visible en el detalle aunque el estado efectivo venga del plugin.

El declarado gana sobre la heurística porque es información del programa, no una
conjetura sobre su pantalla. Si el plugin no tiene nada, y el declarado tampoco,
la heurística sigue siendo la última palabra.

### 5. TTL y ciclo de vida

La declaración caduca a los **10 minutos** desde `at`. El servidor usa el reloj
de pared y refresca antes de leer, así que la caducidad se ve sin depender de que
llegue más salida. Un `working` o `blocked` desaparece con el proceso; `done` y
`error` sobreviven hasta que caduquen. Reafirmar el estado reinicia el reloj.

El TTL existe para que un agente que declaró `working` y se quedó colgado no
deje la sesión mintiendo para siempre; el costo es que un trabajo largo sin
reafirmar vuelve a la heurística.

### 6. `Blocked`, separado de `WaitingPermission`

`Blocked` es un estado nuevo y **no se mapea** a `WaitingPermission`. Un bloqueo
declarado no es un prompt de permiso del plugin: convertirlo en permiso fingiría
un pedido de autorización que nadie hizo y rompería el vocabulario de la bandeja.

- `needs_decision` es `true` para los dos: un bloqueo también espera a una
  persona.
- La bandeja usa el motivo `bloqueo`, con prioridad `permiso > bloqueo > error`.
  Si además hay una decisión de archivo, la fila muestra `permiso · bloqueo`.
- El workflow suma la condición `blocked`, la transición `blocked` a
  `NeedsDecision` y el gate `blocked`, encendido por defecto y aditivo (una
  configuración vieja sin la clave lo recibe encendido).
- La vista de agentes le da icono propio (`?`) y un detalle
  `declarado: blocked · permission · mensaje`; `Prefijo + K` deja `permisos` como
  el permiso del plugin y suma `bloqueo: sí/no`.
- No concede ni quita permisos: es una declaración del programa, no una
  autorización.

### 7. `declared` aditivo, `PROTOCOL` sin subir

`SessionInfo` suma `declared: Option<Declared>` con `serde(default)`. `Declared`
lleva `state`, `kind`, `msg` y `at`. El campo es aditivo y el lector viejo lo
ignora, así que `PROTOCOL` sigue en **1**: subirlo obligaría a un despliegue
coordinado sin necesidad. `harpe-server::session` reexporta los tipos del
detector (`Declared`, `DeclaredKind`, `DeclaredState`) para que los clientes
—`harpe-tui` incluido— no dependan del crate del detector.

### 8. Web

`/api/state` incluye `declared` por sesión. El servidor lo vuelve a sanear
(controles a espacio, recorte, 120 caracteres) porque el texto viene de la salida
de un programa y no se confía en él ni aunque venga del daemon. La fila de sesión
marca `declarado` y el tooltip lleva estado, kind, mensaje y edad: `hace 45s` bajo
el minuto y `hace Nm` después. Es decisión de producto que los segundos se vean
bajo el minuto (`hace 0m` no diría nada); no es un pendiente. La fila envuelve a
390 px sin scroll horizontal.

## Alcance

- La declaración cubre el registro raíz de una sesión; no hay registros por
  subagente ni historial de declaraciones.
- La web y `harpe agents` muestran la declaración; el mux sólo cambia porque
  `Blocked` tiene icono y `needs_decision` lo incluye.
- Fuera de alcance: escribir en GitHub o en el agente, nuevos endpoints, cambiar
  el protocolo y mostrar un mensaje de más de 120 caracteres.

## Tests y verificación (Windows, 2026-12-12)

- `declared_osc_edges` (target nuevo): `ESC BEL` y `ESC X` + `BEL` no declaran y
  la salida posterior llega al emulador. El target sube a **160**.
- Unitarios del detector: chunks partidos, terminadores `ST` y `BEL`, cuerpo
  demasiado largo, reportes malformados, `kind` fuera de `blocked`, texto
  recortado, TTL exacto, precedencia y `mark_closed`.
- PTY real (`harpe-server`): reporte `blocked` con kind y mensaje, `working` y
  `clear`; reporte partido en chunks con el corte afirmado a mitad de secuencia.
- Web (`home_ui`): marca `declarado`, `bloqueo` en la bandeja, tooltip con kind,
  mensaje y edad, contador del título y fila sin scroll a 390 px.
- `inbox`, `capabilities`, `activity` y `serve/state`: motivo y prioridad, fila
  `bloqueo`, edad de la condición, saneo del texto y un burst que deja una fila.
- `verify-all` **160/160** (segunda corrida; el primer intento cayó en un flake
  preexistente de `home_ui`, sin relación con esta slice). `fmt`, clippy
  `-D warnings` y `build --release` en 0.

## Consecuencias

- Un agente sin plugin puede reportar estados reales y dejar de depender de la
  heurística; un agente con plugin sigue mandando por el plugin.
- `Blocked` entra al vocabulario del cockpit (bandeja, agentes, workflow, web)
  sin tocar `PROTOCOL` ni romper clientes viejos.
- La declaración es texto no confiable: se limpia en el detector (base64, sin
  controles, 120) y otra vez en el servidor antes de la web.

## Límites

- **ConPTY.** En Windows a veces se come el `ESC` de `ESC BEL` y trata `ESC X`
  como SOS. Por eso los reportes malformados se juzgan a nivel de bytes y los
  tests de PTY real usan reportes bien formados, en vez de depender de que
  ConPTY reproduzca el byte exacto.
- **La respuesta a la consulta no se observa con un programa PTY real** (sin
  salto de línea, consola bufferizada): la cubre
  `a_support_query_is_answered_on_the_pty`.
- **Un TTL de 10 minutos.** Un trabajo que dura más y no reafirma su estado
  vuelve a la heurística hasta la próxima declaración.
- **Sólo el registro raíz.** `id=` descarta el reporte; `app` y `progress` se
  ignoran. No hay estado por subagente ni historial.
- **Texto acotado.** `msg` y `title` se recortan a 120 caracteres; no hay
  “y N más” ni paginación del mensaje.
- **Una declaración no es una autorización.** No habilita escritura, ni permisos,
  ni acciones: sólo describe el estado.
