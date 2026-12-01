# 0084 — Filtrar y ordenar por consumo en el picker

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `aada442`

## Contexto

`0083` coloreó memoria y CPU por umbral, pero con muchas sesiones seguía faltando
una forma de responder dos preguntas sin recorrer la lista: cuáles pesan y
cuáles están en una banda concreta. El picker ya tenía un motor de filtros
compuesto y un orden por aviso; no había prefijos de recursos ni una tecla de
orden.

## Decisión

1. **Tres prefijos nuevos, las mismas bandas del color.** `memoria:` (alias
   `mem:`) filtra sólo memoria, `cpu:` sólo CPU sumada y `consumo:` el peor de
   ambos. Los valores declarados son `alta`/`alto`, `media`/`medio` y
   `baja`/`bajo`, mapeados exactamente a `ResourceLevel` de `0083`. Un valor
   desconocido no coincide; un prefijo desconocido sigue siendo texto libre.
2. **La negación sigue funcionando.** `-memoria:baja` pide "al menos media" en
   memoria y `-consumo:bajo` pide cualquier banda que no sea normal. No se
   agregan comparadores numéricos ni expresiones regulares.
3. **`o` recorre tres órdenes.** Cerrada la barra y sin formulario ni
   confirmación, `o` cicla `daemon → memoria → cpu`; memoria y CPU ordenan de
   mayor a menor y los empates conservan el orden del daemon. El orden activo
   reemplaza la partición por aviso (`0067`): el operador lo pidió de forma
   explícita y el pie muestra `orden: memoria` o `orden: cpu`. El foco sigue al
   id, no al índice viejo.
4. **El filtro no pierde el orden y el orden no pierde el filtro.** Toda consulta
   se aplica primero y luego se ordena; `r` reconstruye filas conservando query,
   selección, foco y orden. Con la barra abierta, `o` es texto de consulta, igual
   que `j`, `k`, `y` o `c`; sólo las flechas navegan.
5. **`--plain` conserva el orden.** Es una decisión sobre recursos, no sobre el
   estado del detector; el resto de `--plain` no cambia.

## Alcance explícito

- No hay orden ascendente, orden por hijos, persistencia del orden ni orden en
  el daemon; el orden es estado del picker durante esa ejecución.
- No se muestrea de nuevo: se usan memoria/CPU de la última muestra de
  `session.list`, igual que el color y el texto.
- `o` no se usa como prefijo del filtro ni cambia el formulario de sesión nueva;
  el prefijo global `s` de guardar layout queda intacto.
- Sin daemon, protocolo, hooks, configuración global ni escritura.

## Tests

- `picker_filter.rs` pasa de 35 a 38: los prefijos de recursos filtran por banda
  (incluidas negación y valor desconocido), `o` cicla memoria → CPU → daemon
  conservando el foco, y `o` es texto mientras la barra está abierta.
- El motor es el mismo de `harpe agents`, así que la barra lateral acepta los
  prefijos sin una segunda implementación; sus contratos siguen en verde.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all.ps1` en verde (`OK targets: 105`,
  `Failed targets: 0`).

## Verificación (Windows, 2026-11-30)

- PTY real con un daemon privado y tres sesiones: memoria `773.7 MiB` (banda
  media), CPU `100.0%` (banda alta) y base `12.9 MiB`. `o` mostró
  `orden: memoria` y luego `orden: cpu`; la CPU quedó primera, el foco siguió en
  la memoria alta (`?2/3`) y el tercer `o` volvió al orden del daemon.
- `memoria:media` dejó `?1/1` con la sesión de 773.7 MiB, `cpu:alta` dejó
  `?1/1` con la de 100.0% y `-consumo:bajo` dejó `?1/2` con las dos, sin la base.
- `Prefijo+d` desadjuntó. El daemon privado, la terminal y el directorio
  aislado bajo `target/` quedaron cerrados y borrados.

## Consecuencias

- `0084` extiende la gramática de `0064`; cualquier prefijo nuevo debe declararse
  una sola vez para que sidebar y picker no diverjan.
- El orden explícito gana sobre el aviso; si se quiere recuperar la prioridad de
  decisiones, basta con volver a `daemon` con `o`.
- Un futuro orden ascendente o persistido debe ser una decisión nueva, no un
  cambio silencioso de esta tecla.
