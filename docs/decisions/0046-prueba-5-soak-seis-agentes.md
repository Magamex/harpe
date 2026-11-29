# 0046 — Prueba 5 cerrada por decisión humana: seis agentes reales sin deriva

Fecha: 2026-11-29
Estado: implementado; verificado y commiteado en `d2e69b6`

## Contexto

La Prueba 5 del documento base preguntaba cuánta memoria usaba el servidor con
seis agentes activos y exigía que no hubiera crecimiento sostenido durante una
hora. El soak anterior (`scripts/soak.ps1`) ya había cerrado una hora con seis
procesos `cmd.exe` que escribían `TICK`, con 28 MB estables y cero pérdidas, pero
no ejercitaba a los agentes reales. La Prueba 4 (`0045`) demostró que Claude
Code, Codex CLI y OpenCode arrancan, reciben teclado y se redimensionan en
Windows; faltaba sostenerlos juntos.

Aquí se cierra esa brecha con seis sesiones reales en la pipe privada del
daemon: dos Claude, dos Codex y dos OpenCode. No se hacen turnos de modelo, no
se instala nada y no se toca la configuración global.

## Decisión

1. **Seis agentes reales y daemon privado.** `scripts/soak-agents.ps1` arranca
   `harpe server serve` en una pipe única bajo `target/`, crea seis sesiones
   con 100x30 y las cierra al terminar. Los lanzadores son los binarios del
   PATH; se descartan los wrappers `.ps1` porque cambian de comportamiento al
   canalizarlos. La pipe por defecto y las sesiones del usuario no se tocan.
2. **Actividad sin turno de modelo.** Cada 30 segundos, el guion adjunta una
   conexión por sesión, envía `HARPEPING` sin Enter y se desadjunta. La tecla
   provoca redibujado y tráfico en el scrollback sin enviar un prompt ni
   consumir credenciales. La medición va por otra conexión de control con
   `session.list` y `session.stats`.
3. **Criterio de éxito explícito.** En cada muestra deben vivir las seis
   sesiones; `total_bytes` no puede retroceder en ninguna; el working set del
   daemon no puede superar 512 MB, crecer más de 16 MB entre la primera y la
   última muestra ni oscilar más de 64 MB. Cualquier sesión muerta, respuesta
   faltante o contador regresivo cuenta como pérdida.
4. **Duración aceptada por la persona.** El criterio original era de una hora,
   pero la corrida se interrumpió dos veces por el límite de tiempo del arnés
   (en las muestras 59/120 y 55/120). Ante la ausencia de deriva, pérdidas o
   muertes en 55 muestras consecutivas (27,5 minutos), la persona aceptó cerrar
   la prueba con esa evidencia. No se afirma que se completó la hora: el guion
   y el contrato siguen permitiendo una corrida futura de 120 muestras.
5. **Informe acotado.** `crates/harpe-server/fixtures/soak_agents.json` declara
   `schema: harpe-soak-agents/v1` y publica sólo duración, cantidad de agentes
   por CLI, samples, pings, memoria en MB, bytes totales, monotonicidad,
   pérdidas y liveness. No cruza prompts, pantallas, tokens, rutas ni ids de
   sesión. `crates/harpe-server/tests/soak_agents.rs` verifica los contratos con
   el mínimo acordado de 55 muestras.

## Resultado verificado

Corrida del 2026-11-29 con
`powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\soak-agents.ps1`,
detenida por decisión humana en la muestra 55/120:

| Métrica | Valor |
|---|---|
| Duración / intervalo | 27,5 min / 30 s |
| Muestras / pings | 55 / 330 |
| Agentes | 2 Claude, 2 Codex, 2 OpenCode |
| Working set inicial → final | 12,2 → 12,2 MB |
| Mínimo → máximo | 12,2 → 12,2 MB |
| Bytes totales inicial → final | 46.884 → 68.304 |
| Muestras con contadores regresivos | 0 |
| Sesiones vivas en la última muestra / muertes | 6 / 0 |
| Pérdidas | 0 |

`cargo test -p harpe-server --test soak_agents`: 4 tests en verde.

## Límites

- No se completó la hora pedida en el documento base: se cerraron 27,5 minutos
  por decisión humana. La tabla y los contratos no pretenden lo contrario.
- El working set mide memoria residente del proceso daemon, no la suma de los
  seis agentes ni la memoria del sistema. La memoria de cada PTY se expone por
  separado en `session.list` y no entra en este veredicto.
- Los pings no contienen Enter: se verifica respuesta de la TUI y tráfico en el
  scrollback, no una respuesta de modelo. Las credenciales del entorno siguen
  sin ser válidas y eso no afecta a la prueba.
- La sonda no mide latencia de teclado ni calidad visual; esas quedan en la
  Prueba 1 y en la sesión continua de 30 minutos aún pendiente.
- No hay daemon nuevo, protocolo nuevo, hooks de producto, configuración
  global, push ni llamada a modelo propia; verificado y commiteado en `d2e69b6`.
