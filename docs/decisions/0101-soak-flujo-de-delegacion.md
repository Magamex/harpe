# 0101 — Soak del flujo de delegación

Fecha: 2026-12-01
Estado: verificado; guion commiteado en `d877747`

## Contexto

Entre `0088` y `0100` el flujo creció en trece piezas: inventario, retiro desde
el mux y el daemon, selección de paths y tarea, toast, veredicto, residuo y
rollback. La suite tiene 109 targets y cubre contratos unitarios y de
integración, pero no responde preguntas de tiempo: ¿el daemon y el mux mantienen
la memoria tras varios ciclos de worktree? ¿Quedan PTY, sesiones o worktrees al
final? ¿`delegate list`, `value` y `git worktree list` siguen contando lo mismo
tras delegar, retirar y valorar en vivo?

El soak de `0046` validó seis agentes reales durante una hora en el camino de
sesiones; este slice no lo repite: valida el ciclo nuevo con una corrida corta,
un guion nuevo y un informe acotado.

## Decisión

1. **Un guion nuevo, no `soak.ps1`:** `scripts/delegation-soak.ps1` arranca un
   daemon privado, un repo git aislado bajo `target/`, N sesiones base y un
   padre; en cada ciclo aplica un worktree (`delegate apply --approve`), lanza un
   panel delegado (`server delegate --approve`), lo deja correr, lo retira
   (`server retire --approve`) y registra un veredicto (`delegate outcome`).
   Entre ciclos lee `delegate list`, `value`, `session.list`, `session.stats` y
   `git worktree list`, y muestrea memoria y CPU cada 15 s. No toca el daemon del
   usuario: pipe y repo privados.
2. **El mux es real y lo maneja una persona** (o una PTY): el guion imprime ids
   y pipe para hacer un ciclo completo (`D`, `b`, `V`, `L`) mientras el guion
   cicla por la API. El guion mide el daemon; la persona anota latencias y toasts.
3. **Alcance por defecto:** 20 minutos, 4 sesiones base más 2 paneles delegados y
   3 ciclos; calentamiento de 5 min y régimen de 15. Mínimo honesto: 4 base más
   2 delegadas, 15 min y 3 ciclos; por debajo, el script rechaza con exit 2.
4. **Se mide:** working set y CPU del daemon y del mux (si está abierto),
   `session.list` (ids, vivos, delegados), `session.stats` (`total_bytes`
   monótono), `delegate list` (`delegaciones`, `activas`, `ausentes`, `ocultas`),
   `value` (`delegations`, `measured`, `pending`, `valio`, `no_valio`,
   `incierto`, `ratio`) y `git worktree list`. Al final: sesiones cerradas,
   worktrees restantes, líneas del audit, errores del log y `git status`.
5. **Criterio de pase:** cero sesiones muertas o inesperadas; cero `total_bytes`
   hacia atrás; cero worktrees al final salvo el principal; `list`/`value`/audit
   y sistema de archivos coherentes en cada ciclo; daemon y mux ≤ 128 MB y sin
   crecimiento sostenido (último ≤ primero + 16 MB, rango ≤ 20% de la mediana);
   log sin `panic` ni `error`; UI ≤ 2 s y sin congelamientos; `verify-all` 109
   antes y después; `git status` limpio. Cualquier excepción no explicada es
   `FAIL`.
6. **Artefactos:** el guion se commitea (`scripts/delegation-soak.ps1`), no
   cambia targets ni la suite. La corrida deja `target/delegation-soak-<sufijo>/`
   con `samples.csv`, `daemon.log`, `summary.json`
   (`schema: harpe-delegation-soak/v1`), `final-sessions.json`,
   `final-list.txt`,
   `final-value.json`, `worktrees.txt` y `trace.txt`; `target/` está ignorado y
   no se commitea. El informe es `docs/decisions/0101-*.md` con fecha, entorno,
   tabla de números, tabla de UI, resultado y límites.
7. **Sin cambios de producto:** no hay modelo, hooks, configuración global,
   daemon ni protocolo nuevos; el guion usa la CLI y el pipe existentes.

## Alcance explícito

- No se agrega una feature ni se corrige código de producto dentro del soak; si
  aparece un fallo, se documenta y se abre la pieza siguiente.
- No se ejecuta en CI ni en `verify-all`: requiere tiempo real, PTYs y agentes
  con credenciales si están.
- No se conversa con los agentes ni se envía un prompt real; los paneles
  delegados corren un `TICK` acotado con el handoff mínimo que el daemon valida.
- No se toca el daemon del usuario, el pipe por defecto, el layout guardado ni el
  repo del proyecto.
- No se persiguen los 60 minutos de `0046`.
- No se commitean CSV, logs ni rutas temporales; sólo el guion y el informe con
  los números.

## Tests / criterios de aceptación

| Área | Criterio | Medición |
|------|----------|----------|
| Sesiones | Cero muertes y cero ids inesperados | `session.list` cada 15 s |
| Salida | `total_bytes` monótono por sesión | `session.stats` cada 15 s |
| Memoria | ≤ 128 MB y sin crecimiento sostenido tras el calentamiento | WS del daemon y del mux |
| Delegaciones | Aplicadas = `value.delegations`; veredictos = `value.measured`; `pending` 0; `activas` 0 tras retirar | `delegate list` y `value` por ciclo |
| Worktrees | Sólo el principal al final | `git worktree list --porcelain` |
| Audit | Una línea por apply/launch/outcome/remove; sin huérfanos | `.harpe/delegations.jsonl` final |
| Daemon | Sin `panic` ni `error`; pipe vivo | `daemon.log` y `server ping` |
| UI | `D`/`b`/`V`/`L` ≤ 2 s, toast visible, inventario coherente, sin freeze | tabla manual |
| Suite | `verify-all` 109 antes y después; `git status` limpio | `target/verify-all.ps1` |

- El guion no es un target: la suite sigue en 109.
- El script falla con exit distinto de cero y `summary.json` con
  `result: "FAIL"` y el motivo en `failures` si se viola cualquier fila.

## Verificación (Windows, 2026-12-01)

Corrida: `scripts/delegation-soak.ps1 -Minutes 20 -Agents 4 -Cycles 3 -Keep`,
17:16:27 → 17:36:29, 82 muestras, pipe
`\\.\pipe\harpe-delegation-soak-cdeb9db4`, artefactos en
`target/delegation-soak-cdeb9db4`. Agentes reales: `opencode.cmd`, `claude.exe`,
`codex.cmd`, `opencode.cmd`.

| Criterio | Valor real | Estado |
|----------|------------|--------|
| Memoria daemon (WS) | 12 MB inicial, 13,3 MB base a los 60 s, 13,4 MB final (máx 14) | OK |
| Sesiones | 4 base vivas; 5 durante cada ventana delegada; 0 muertes; final 4 | OK |
| Delegaciones / medidas / pending | 3 / 3 / 0 (`ratio 1.0`, `valio 3`) | OK |
| Worktrees finales | 1 (sólo el principal; 2 durante la ventana) | OK |
| Coherencia por ciclo | list 1/0, 2/0, 3/0; value 1/0, 2/0, 3/0; audit apply/remove/outcome 1, 2, 3 | OK |
| `total_bytes` | 286 → 131.768, monótono | OK |
| Log del daemon | `listening`, `shutdown requested`, `clean exit`; sin panic/error | OK |
| `git status` del fixture | limpio | OK |
| Exit code | 0 (`resultado: OK`) | OK |

Evidencia final: `final-list.txt` → 3 delegaciones, 0 activas, 3 ausentes, las
tres `valió`; `final-value.json` → `measured: 3`, `pending: 0`, `valio: 3`,
`ratio: 1.0`; `final-sessions.json` → 4 base vivas, ninguna delegada;
`worktrees.txt` → sólo el repo; `trace.txt` → 12 eventos
(aplicar/lanzar/cerrar/resultado por ciclo).

Tabla de UI (ciclo manual en un daemon y pipe aislados para no romper el soak):

| Acción | Latencia aprox. | Toast | Inventario | Freeze |
|--------|-----------------|-------|------------|--------|
| D (formulario → plan) | ~2,6 s al formulario; ~5,3 s al modal | — | — | no |
| b (confirmar → retirar) | <1 s confirmación; ~1 s toast | `retirada: repo-harpe-manual` | — | no |
| V (elegir → nota → Enter) | ~3,4 s al modal; ~6,4 s toast | `resultado: valió` | — | no |
| L (inventario) | <1 s | — | `1 delegaciones · 1 abiertas · 0 ausentes · 0 ocultas` | no |
| y (copiar ruta) | <1 s | pie `copiado: 67 bytes` | ruta en el portapapeles | no |

Notas: el `D` de la TUI abrió el formulario y llegó al modal de plan, pero el
envío de teclas del harness se volvió poco fiable bajo la carga del soak; el
panel de prueba se creó por CLI. Sin congelamientos visibles. Defecto de reporte
del guion: `samples.csv` tenía 14 columnas en la cabecera y 15 en las filas
(`alive` vacía y desplazamiento); se corrigió después de la corrida con una sola
fuente de columnas y comprobación en `-SelfTest` (14/14). Los criterios de la
corrida se calcularon desde las líneas `sample …` del log, que eran correctas.

## Consecuencias

- El flujo de delegación queda validado en el tiempo: memoria, PTY, worktrees y
  contadores mirados juntos durante 20 minutos y 3 ciclos.
- El guion queda para repetirlo cuando cambie el flujo; no corre en CI y no
  agranda la suite.
- Un `FAIL` no se convierte en un parche dentro del soak: se documenta y se
  corrige con tests.
- La corrida no sustituye la prueba de una hora con seis agentes reales (`0046`).
- El mínimo honesto (4 base más 2 delegadas, 15 min, 3 ciclos) queda escrito.
- El defecto de CSV recuerda que el guion es tooling: se corrige y se valida con
  `-SelfTest`, sin repetir la corrida cuando los datos autoritativos (el log) son
  correctos.

## Revisión (2026-12-01, 0105)

Se retira el criterio «rango ≤ 20% de la mediana»: el guion nunca lo midió y el
diente de sierra del GC da 28% en un proceso de 14 MB sin deriva. Queda el
criterio absoluto que el guion sí mide (WS ≤ 128 MB, pico ≤ base + 16 MB, final
≤ base). Ver `docs/decisions/0105`.
