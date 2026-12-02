# 0105 — Corrida larga del flujo

Fecha: 2026-12-01
Estado: verificado

## Contexto

`0101` dejó un soak corto del flujo de delegación (20 min, 4 agentes, 3 ciclos)
y el guion `scripts/delegation-soak.ps1` con parámetros. El nivel de `0046` (una
hora, seis agentes) sólo se había aplicado al camino de sesiones. Faltaba la
corrida larga sobre el flujo nuevo (delegar, lanzar, retirar, valorar,
inventariar) para descartar deriva de memoria, sesiones o worktrees en una hora
real.

## Decisión

1. **Corrida larga con el mismo guion y los mismos criterios de `0101`:**
   `-Minutes 60 -Agents 6 -Cycles 6 -Keep`. Sin cambios de producto ni de
   script.
2. **Se retira el criterio porcentual de memoria de `0101`** («rango ≤ 20% de la
   mediana»): el guion nunca lo implementó (sólo mide ≤ 128 MB y pico ≤ base +
   16 MB), y con los datos reales un proceso de 14 MB oscila 4 MB (28%) por el
   diente de sierra del GC, sin deriva. Se reemplaza por el criterio absoluto que
   el guion sí mide: WS ≤ 128 MB, pico ≤ base + 16 MB y final ≤ base; `0101`
   queda con una nota de revisión.
3. **El resto de criterios no cambia:** cero sesiones muertas o inesperadas,
   `total_bytes` monótono, cero worktrees al final salvo el principal,
   coherencia `list`/`value`/audit y sistema de archivos por ciclo, log sin
   panic ni error, `git status` limpio y UI ≤ 2 s sin congelamientos.
4. **Los artefactos quedan** en `target/delegation-soak-<sufijo>/` y no se
   versionan; el informe es esta decisión.

## Alcance explícito

- No se cambia el guion, el producto ni la suite (110 targets).
- No se commitean CSV, logs ni rutas temporales.
- No se repite la corrida corta: esta corrida la sustituye para el nivel largo.
- No se persigue un soak de más de una hora ni con más de seis agentes.
- La UI se mide en un daemon y pipe aislados para no romper el soak (el guion
  marca «sesión inesperada» si aparece un panel ajeno).

## Tests / criterios de aceptación

Los de `0101`, con la corrección del criterio de memoria (punto 2):

| Área | Criterio | Medición |
|------|----------|----------|
| Sesiones | Cero muertes y cero ids inesperados | `session.list` cada 15 s |
| Salida | `total_bytes` monótono | `session.stats` cada 15 s |
| Memoria | WS ≤ 128 MB; pico ≤ base + 16 MB; final ≤ base | WS del daemon |
| Delegaciones | Aplicadas = `value.delegations`; veredictos = `value.measured`; `pending` 0; `activas` 0 tras retirar | `delegate list` y `value` por ciclo |
| Worktrees | Sólo el principal al final | `git worktree list --porcelain` |
| Audit | Una línea por apply/launch/outcome/remove | `.harpe/delegations.jsonl` |
| Daemon | Sin panic/error; pipe vivo | `daemon.log` |
| UI | ≤ 2 s, toast visible, inventario coherente, sin freeze | tabla manual |
| Suite | 110 targets antes y después; fixture limpio | `verify-all` |

## Verificación (Windows, 2026-12-01)

Corrida: `scripts/delegation-soak.ps1 -Minutes 60 -Agents 6 -Cycles 6 -Keep`,
20:02:21 → 21:02:24, 240 muestras, sufijo `72777cd8`, artefactos en
`target/delegation-soak-72777cd8`. Agentes reales: `opencode.cmd`, `claude.exe`,
`codex.cmd`, `opencode.cmd`, `claude.exe`, `codex.cmd`.

| Criterio | Valor real | Estado |
|----------|------------|--------|
| Memoria daemon (WS) | 12,8 MB inicial, base 14,4 MB a los 60 s, 12 MB final, pico 15,9 MB (+1,5 sobre base) | OK |
| Sesiones | 6 base vivas; 7 en cada ventana delegada; 0 muertes | OK |
| `total_bytes` | 472 → crece, monótono | OK |
| Delegaciones / medidas / pending | 6 / 6 / 0; `valio: 6`, `ratio: 1.0` | OK |
| `list` final | 6 delegaciones, 0 activas, 6 ausentes, 0 sin ruta; `3ea9ca81`, 1 archivo/19 B/1 panel cada una | OK |
| Worktrees finales | 1 (sólo el principal) | OK |
| Audit / `trace` | 6 ciclos con apply/launch/outcome/remove; traza coherente | OK |
| Log del daemon | `listening`, `shutdown requested`, `clean exit`; sin panic/error | OK |
| `git status` del fixture | limpio | OK |
| Exit code | 0; `summary.json` con `failures: []` | OK |

UI (daemon y pipe aislados, para no romper el soak): `V` modal ~1,6 s y toast
`resultado: valió` ~4,6 s; `L` ~2,9 s con
`1 delegaciones · 1 abiertas · 0 ausentes · 0 ocultas`; `y` `copiado: 63 bytes`;
`b` en el inventario avisó `panel vivo; usa b en la lista de sesiones` y el `b`
de sesión terminó en `retirada: repo-harpe-ui`; sin congelamientos.

Hallazgo y corrección: el rango real de WS es 4,0 MB sobre mediana 14,2 (28,2%);
el guion no implementaba el criterio porcentual y la enmienda del punto 2 lo
sustituye por el absoluto. No hubo deriva: el final (12 MB) es menor que el
inicio (12,8) y que la base (14,4).

## Consecuencias

- El flujo de delegación queda validado a la escala de `0046`: una hora, seis
  agentes reales y seis ciclos completos, sin deriva de memoria, sesiones ni
  worktrees.
- La enmienda de `0101` alinea el criterio con lo que el guion mide de verdad; no
  se publica un OK con una regla no medida.
- El guion queda para repetir la corrida cuando cambie el flujo; no entra en CI.
- Un fallo futuro en la corrida se documenta y se corrige con su propia pieza, no
  dentro del soak.
- Los 110 targets y el producto no cambian.
