# 0047 — Prueba 1: sonda automática de 10 minutos con OpenCode real

Fecha: 2026-11-29
Estado: sonda automática verificada; revisión visual humana completada sin artefactos

## Contexto

La Prueba 1 del documento base pide 30 minutos de uso real sin artefactos, con
redimensionado y scroll correctos. Por decisión humana se acorta la sonda
automática a 10 minutos; el checklist visual se ejecutó por separado en 30
minutos y se registró más abajo. El spike anterior dejó la parte automática
cerrada (emulador elegido, prototipo interactivo y reproducción de una sesión
real sin diferencias) y dos observaciones humanas: el pegado en Windows llegaba
como teclas sueltas y el parpadeo al redimensionar también aparecía en una
consola común con OpenCode, así que no era defecto del visor. En el repo real
el pegado y el resize ya se verificaron en el attach con OpenCode; faltaba la
sesión continua.

Una corrida de 30 minutos no puede reemplazar la mirada humana: la sonda no
juzga si un carácter quedó mal dibujado. Esta decisión separa las dos mitades
en vez de mezclarlas.

## Decisión

1. **Sonda con código real, no simulación.**
   `crates/harpe-client/examples/prueba1_probe.rs` adjunta una sesión real con
   el mismo `Client` que el visor, alimenta el `Emulator` real con los bytes
   del PTY, dibuja con el `Renderer` real sobre un `TestBackend` y envía las
   entradas con `key_to_bytes`, `paste_to_bytes`, `focus_to_bytes` y
   `mouse_to_bytes` de `harpe-client`, que son las mismas funciones que usan
   `harpe attach` y `harpe mux`. No hay nueva lógica de emulación ni de
   traducción de entrada.
2. **Ocho pasos programados y acotados.** La sonda ejecuta los ocho pasos del
   protocolo manual del documento base repartidos por la duración pedida: en la
   corrida de 10 minutos van a las minutes 1, 2, 3, 4, 5, 6, 7 y 8: prompt corto, `Esc`, flechas, Tab/Mayús+Tab, pegado entre corchetes,
   tres resizes, foco y mouse. Cada paso registra si envió bytes, nunca qué
   texto apareció en pantalla. Entre pasos envía un espacio sin Enter cada
   30 segundos para sostener el redibujado sin disparar turnos de modelo.
3. **Daemon privado y sin credenciales.** `scripts/prueba1-emulation.ps1`
   arranca `harpe server serve` en una pipe única bajo `target/`, crea una
   sesión de OpenCode a 100x35, lanza la sonda como proceso independiente y
   muestrea el working set del daemon cada 30 segundos. No toca
   `\\.\pipe\harpe`, no instala nada, no escribe `AGENTS.md` ni configuración
   global. Las credenciales no son necesarias: se mide la TUI, no una
   respuesta de modelo.
4. **Veredicto partido.** El informe lleva `verdict: PRUEBA1_PROBE OK` para la
   mitad automática y `visual_review: "pendiente"` para la humana. El contrato
   en `crates/harpe-server/tests/prueba1_emulation.rs` exige que ese texto
   siga diciendo `pendiente`: la sonda no puede afirmar que no hubo artefactos.
   El resultado humano se registró aparte y no reescribe ese campo de la sonda.
5. **Tabla acotada.** `crates/harpe-server/fixtures/prueba1_emulation.json`
   publica contadores de render, entrada, scrollback, emulador, memoria y
   liveness, además de las etiquetas de los ocho pasos. No cruza prompts,
   pantallas, tokens, rutas ni ids de sesión.

## Resultado verificado

Corrida del 2026-11-29 a las 02:02 con
`powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\prueba1-emulation.ps1 -Minutes 10`:

| Métrica | Valor |
|---|---|
| Duración / agente / superficie | 10 min / OpenCode / attach |
| Pasos ejecutados | 8 de 8, con bytes enviados en cada uno |
| Bytes de PTY procesados por el emulador | 982.203 |
| Frames dibujados | 3.717 |
| Tiempo medio / máximo por frame | 0,946 ms / 2,97 ms |
| Frames omitidos por FPS | 4.214 |
| Entrada | 41 eventos de tecla, 1 pegado, 3 foco, 3 mouse, 3 resize |
| Scrollback | 55 líneas de 10.000; offset final 0 |
| Working set del daemon | 10,6 → 10,6 MB (min = max = 10,6) |
| Sesión al final / muertes | viva / 0 |
| Veredicto automático | `PRUEBA1_PROBE OK` |
| Revisión visual | completada sin artefactos (`PRUEBA1 VISUAL OK`) |

`cargo test -p harpe-server --test prueba1_emulation`: 4 tests en verde.

## Revisión visual humana

Ejecutada el 2026-11-29 desde la consola anfitriona con `harpe server attach`
sobre una pipe privada, durante 30 minutos. La persona que la hizo reportó los
doce puntos del checklist en verde y ningún hallazgo con minuto. Veredicto:
`PRUEBA1 VISUAL OK`.

El campo `visual_review: "pendiente"` del fixture sigue intacto: pertenece al
informe de la sonda y la sonda no puede hacer esta afirmación.

El piloto de 1 minuto no se presenta como resultado: sólo validó el arnés.

## Checklist para la revisión visual humana

La hace una persona desde su consola, con `harpe mux` sobre el mismo daemon
privado o con `harpe server attach`, y anota el minuto de cada hallazgo.

- [x] Minuto 0-2: arranca OpenCode dentro del panel y la pantalla alternativa
      queda activa.
- [x] Minuto 2-5: prompt corto y Enter; aparece la respuesta.
- [x] Minuto 5-8: `Esc` durante una respuesta; cancela sin salir del panel.
- [x] Minuto 8-11: flechas arriba/abajo e izquierda/derecha en el prompt.
- [x] Minuto 11-14: Tab y Mayús+Tab; no insertan texto.
- [x] Minuto 14-17: pegado de varias líneas; queda en el cuadro, no se envía
      como mensaje.
- [x] Minuto 17-20: tres resizes; el contenido se reacomoda. Anotar si el
      parpadeo transitorio aparece también en una consola común con OpenCode.
- [x] Minuto 20-23: cambiar el foco a otra ventana y volver.
- [x] Minuto 23-26: Mayús+RePág y Mayús+AvPág. Si OpenCode siempre usa la
      pantalla alternativa, anotar «no aplica» como en el spike.
- [x] Minuto 26-29: clic, arrastre y rueda sobre la interfaz.
- [x] Minuto 29-30: `Ctrl+Shift+Q`; sale, la consola queda normal, con el
      cursor visible y sin eco duplicado.
- [x] Al terminar: `echo OK` responde en la consola anfitriona.

Cualquier carácter mal dibujado, resto al desplazar o parpadeo se anota con el
minuto y se decide si corresponde al emulador, al PTY o al propio OpenCode.

## Límites

- La sonda mide la ruta compartida por `attach` y `mux`, pero no levanta el
  layout de varios paneles. La cobertura visual del mux sigue en las decisiones
  del MVP.
- `TestBackend` dibuja en memoria: el render se mide de verdad, pero no pasa
  por la consola anfitriona. Por eso la revisión visual se registró por
  separado y no se mezcló con la sonda.
- OpenCode vive en pantalla alternativa, así que el scrollback de nuevas
  líneas puede quedar en cero; el protocolo manual ya marca Mayús+RePág como
  «no aplica» en ese caso.
- Los pings no incluyen Enter: no hay turno de modelo, no se validan
  credenciales y no se mide latencia de respuesta del agente.
- No hay daemon nuevo, protocolo nuevo, hooks, configuración global, commit,
  push ni llamada a modelo propia.
