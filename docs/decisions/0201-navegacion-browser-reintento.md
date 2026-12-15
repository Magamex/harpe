# 0201 — Navegación de `browser check` con reintento acotado

Fecha: 2026-12-14
Estado: implementado; commiteado en `21b03b3`

Base: `cbf165f` (0.37.0 publicada).

## Contexto

`harpe browser check` navega con `Page.navigate` (timeout de 10 s) y espera
`Page.loadEventFired`. En Windows CI aparecieron dos síntomas: el timeout de
`Page.navigate` en una primera navegación, y la pérdida de `Page.loadEventFired`
en una página que sí terminó de cargar. La 0.36 lo dejó como artefacto
preexistente del harness: `/slow` como primer chequeo del proceso podía perder el
evento, y el caso que no lleva flags usaba `/clean` para esquivarlo.

El problema no es la página: es que el harness trataba un timeout de transporte y
un evento perdido como si fueran lo mismo, y no tenía forma de distinguirlos ni de
recuperarse de ninguno.

## Decisión

### 1. Un reintento acotado de `Page.navigate`

Si `Page.navigate` vence su timeout, se reintenta **una** vez (`NAVIGATE_ATTEMPTS
= 2`), y sólo si queda al menos 1 s de presupuesto (`MIN_NAVIGATE`). Cada intento
usa `min(restante del deadline, 10 s)` (`NAVIGATE_TIMEOUT`), así el reintento
nunca alarga el check.

Antes de reintentar se drenan los eventos que dejó el intento viejo
(`take_events`) y se entregan al colector: una consola o una excepción de la
página anterior no debe perderse ni confundirse con la nueva. El primer timeout
queda como nota en `problems` (`intento 1 de 2; se reintenta`), visible en la
evidencia.

No se reintentan los errores que no son de timeout: una conexión cerrada o un
`errorText` del navegador (`net::ERR_…`) no son transitorios y reintentarlos sólo
repetiría el resultado. Dos timeouts seguidos dejan `failed = true`: el navegador
está colgado y se mata como antes.

### 2. Espera de carga en tramos con fallback `readyState`

`Page.loadEventFired` se espera en tramos de 2 s (`LOAD_SLICE`) dentro de una
ventana de hasta 30 s (`LOAD_WINDOW`) o lo que quede del deadline. Si un tramo
vence, se sondea `document.readyState` con `min(restante, 3 s)`
(`READY_PROBE_TIMEOUT`) y se acepta **sólo** `"complete"`: la página está lista
aunque el evento se haya perdido, y queda la nota `loadEventFired no llegó;
document.readyState=complete` en `problems`.

`"interactive"`, `"loading"` o una sonda que falla no cargan la página: se sigue
esperando el evento hasta que la ventana expire. Al expirar, el check falla con
`timeout esperando Page.loadEventFired` y `loaded = false`; el navegador **no** se
mata por eso (`failed = false`), porque un evento perdido no implica un proceso
colgado. Una página con un recurso que nunca responde no llega a `complete` y
sigue fallando.

La espera normal no agrega sondas: si el evento llega en el primer tramo, no hay
`Runtime.evaluate`.

### 3. `CdpError` tipado y `CdpDriver` inyectable

`Cdp` devuelve `CdpError::Timeout` o `CdpError::Other` en lugar de `String`, con
el mismo texto en `Display` para no cambiar lo que se imprime. La navegación y la
carga viven en `navigate_and_load<D: CdpDriver>`, y los tests las manejan con un
`FakeDriver` que guiona cada `call`, `wait_event` y `take_events` y registra los
timeouts recibidos. Así el reintento, el fallback y los límites de tiempo se
prueban sin un navegador real; un test de integración cubre el caso real de una
página con un recurso colgado (`/hang` + `/never`).

### 4. Opciones descartadas

- **Subir sólo el timeout de 10 s.** Hace más lento un cuelgue real y no arregla
  un evento perdido.
- **Reintentar ante `errorText`.** El navegador ya dijo que la carga falló; el
  reintento repite el mismo error y esconde la causa.
- **Usar `DOMContentLoaded`.** Cambia el significado de “cargada” para todos los
  checks y dejaría correr las esperas antes de que la página termine.
- **Sondear `readyState` sin ventana.** Una página puede quedar `interactive`
  para siempre; hace falta el evento como camino principal y una ventana acotada
  para el fallback.
- **Un hook de test en producción.** Un flag o variable de entorno para simular
  la pérdida agrega superficie real; el driver inyectable prueba lo mismo sin
  tocar el binario.

## Alcance

- Navegación y carga de `browser check`: reintento, fallback y errores tipados,
  más los tests unitarios y de integración.
- Sin cambios en los flags, en `/api/*`, en `serve`, en layout/ratios ni en
  `PROTOCOL`. La evidencia sigue en `harpe-evidence-browser/v1` sin campos nuevos:
  el reintento y el fallback son notas en `problems`.
- Fuera de alcance: reintentar otros comandos CDP, cancelar la navegación,
  cambiar el timeout configurable del check y tocar el `setup` de 5 s.

## Tests y verificación (Windows, 2026-12-14)

- `browser/mod` (unitarios con `FakeDriver`): el reintento ocurre una vez y
  conserva el primer problema; dos timeouts dan `failed`; un error real o un
  `errorText` no se reintentan; sin 1 s de presupuesto no hay reintento; el
  fallback `complete` carga con su nota; `interactive`/`loading` siguen esperando
  el evento; una sonda fallida no falla la carga sola; el camino verde no sonda
  `readyState`; cada timeout queda acotado por el deadline y por su constante.
- `browser/cdp`: `CdpError` conserva el texto en `Display` y en `String::from`.
- `tests/browser`: una página con un recurso colgado (`/hang` con `/never`)
  termina en fallo por timeout, sin perfil residual y por debajo del límite del
  proceso; la página limpia termina con `problems` vacío.
- Prueba real: el reintento se verificó con un servidor que retiene el primer
  documento; el fallback `complete` no se pudo reproducir con Edge real y queda
  cubierto por los unitarios.

## Consecuencias

- Un timeout de transporte en la primera navegación deja de ser un fallo
  aleatorio: se reintenta una vez y la evidencia dice que hubo reintento.
- Un evento de carga perdido no obliga a matar el navegador si la página está
  completa; si no lo está, el check sigue fallando como corresponde.
- La navegación se puede probar sin navegador, con guiones de driver, y el
  comportamiento bajo cada timeout queda afirmado en unitarios.

## Límites

- **El fallback no se reprodujo con Edge real.** En la práctica el evento llega;
  el caso `complete` sin evento lo cubren los unitarios con `FakeDriver`.
- **El reintento es sólo para `Page.navigate`.** Otros comandos CDP no se
  reintentan.
- **Una página colgada sigue fallando.** El fallback sólo acepta `complete`; un
  recurso que nunca responde no llega y el check termina en timeout.
- **El `setup` sigue fuera del deadline.** Los 5 s de `setup` (enable, viewport,
  etc.) son preexistentes y no se tocaron; el deadline del check corre después.
- **La evidencia no cambia de schema.** El reintento y el fallback dejan notas
  en `problems`; `harpe-evidence-browser/v1` y sus campos quedan igual.
- **`issueSeq`/`pullSeq` y el `scrollWidth` a 390 siguen manuales.** Ese límite de
  la home no lo cambia esta pieza.
