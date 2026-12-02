# 0115 — No repintar instantáneas viejas

Fecha: 2026-12-02
Estado: implementado; verificado y commiteado en `30a4767`

## Contexto

`draw_inner` comparaba sólo igualdad: `last_version == Some(snapshot.version)`
saltaba el frame. Si llegaba una instantánea más vieja (versión menor), la
comparación fallaba y el dibujo dependía del tope de FPS (`min_interval`, 100 µs
a 10 000 fps). En una máquina rápida el frame se saltaba por casualidad; en una
lenta pasaban los 100 µs y el renderer pintaba contenido viejo. Eso explicaba el
test flaky de `0112`/`0114`
(`el_overlay_de_ayuda_se_dibuja_y_se_quita...`) y, en producción, un posible
parpadeo si un cliente entregaba una instantánea atrasada.

El renderer ya tenía `last_version`, `frames_skipped_unchanged` y
`frames_skipped_fps`; faltaba distinguir «misma versión» de «versión anterior».

## Decisión

1. **Guard monótono antes de la igualdad:** en `draw_inner`, tras calcular
   `overlay_changed`, si `last_version` es `Some(último)` y
   `snapshot.version < último`, se incrementa `frames_skipped_stale` y se
   devuelve `false` sin tocar `last_version`, `last_overlay` ni `last_draw`. El
   chequeo de igualdad (`==` y sin overlay) queda después y conserva
   `frames_skipped_unchanged`.
2. **Contador propio:** `RenderStats` gana `frames_skipped_stale: u64` (cero por
   defecto). No se reutiliza `frames_skipped_unchanged`: una versión vieja no es
   «sin cambios» y `--stats` debe poder distinguirlas. El campo es aditivo en el
   JSON.
3. **El guard gana a los overlays:** la ayuda, la barra, la búsqueda y la copia
   siguen forzando un redibujo con la misma versión (`overlay_changed`); con una
   versión menor el guard las frena. No se pinta un panel sobre contenido que ya
   no corresponde.
4. **`draw_now` respeta el guard:** sólo ignora el tope de FPS (como ya
   documenta); una versión más nueva se dibuja, una igual se salta por la caché y
   una anterior se cuenta como stale y no se pinta.
5. **El test flaky se vuelve determinista:** el último
   `draw_if_changed(&snapshot_viejo)` del test de overlay ya no depende de que
   hayan pasado 100 µs; la versión es menor y el guard devuelve `false`. Sin
   sleeps; se añade la comprobación de `frames_skipped_stale`.
6. **Sin más cambios:** no se tocan `ScreenSnapshot`, la emulación, los overlays
   ni los llamadores; no hay daemon, protocolo, modelo, hooks ni configuración
   global.

## Alcance explícito

- No se valida que la versión sea consecutiva: sólo importa que no retroceda; un
  salto (de 3 a 7) se dibuja.
- No se reordena ni se espera una instantánea futura; una vieja se descarta.
- No se cambia el tope de FPS ni la caché de overlay, barra, búsqueda o copia; el
  guard es una condición más, previa.
- No se agrega buffer de instantáneas ni reintentos.
- No se toca el formato de `ScreenSnapshot` ni los tests de emulación.
- Sin daemon, protocolo, modelo, hooks ni configuración global.

## Tests

- `crates/harpe-client/src/render.rs` pasa de 24 a 26:
  1. `older_snapshots_are_never_repainted`: versiones N, N+1 y N+2; dibujar N y
     N+1 devuelve `true`; N después `false` y stale 1; N+1 otra vez se salta por
     igualdad; N+2 dibuja; N+1 después `false` y stale 2; 3 frames dibujados. Sin
     sleeps.
  2. `draw_now_respects_the_same_monotonic_cache`: a 1 fps, `draw_now(N)` dibuja,
     `draw_now(N+1)` dibuja (ignora FPS), `draw_now(N)` da `false` más stale y
     `draw_now(N+2)` dibuja.
- El test `el_overlay_de_ayuda_se_dibuja_y_se_quita_sin_cambiar_el_snapshot`
  conserva su secuencia y su último `assert!(!...)`, y ahora exige
  `frames_skipped_stale == 1`.
- `renderer_no_redibuja_sin_cambios`, `draw_now_ignorea_el_tope_de_fps`, barra,
  búsqueda y copia siguen verdes.
- `cargo test -p harpe-client --lib` 8 veces seguidas: 26/26 siempre.
  `cargo test -p harpe-client` (todos los targets): 56 tests OK.
  `OK targets: 110`, `Failed: 0`.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings` y
  `build --release` en verde.

## Verificación (Windows, 2026-12-02)

- `harpe view --stats <stats.json> -- cmd.exe /c "echo A & echo B"`: JSON con
  `frames_drawn: 2`, `frames_skipped_unchanged: 2`, `frames_skipped_fps: 1`,
  `frames_skipped_stale: 0`, `exit_reason: child_exit` y `child_exit: 0`.
- El envío de F1/F2 por PTY no llega como tecla (limitación del transporte: las
  secuencias se escriben como texto); la ayuda y la búsqueda del visor quedan
  cubiertas por los tests del renderer, que pasan.
- `harpe mux` con dos paneles (`UNO` y `DOS`): abrir y cerrar ayuda, historial y
  picker los deja intactos y con su contenido actual, sin restos ni contenido
  viejo.
- La instantánea vieja se comprueba en los tests nuevos: se descarta con
  `frames_skipped_stale` y el buffer y `last_version` conservan lo último
  dibujado; `draw_now` respeta el mismo guard aunque ignore el tope de FPS.

## Consecuencias

- Una instantánea atrasada ya no puede repintar contenido viejo: el renderer es
  monótono y el fallo deja de depender del tiempo de la máquina.
- El test de overlay queda estable sin sleeps ni tolerancias;
  `frames_skipped_stale` hace visible el caso si vuelve a aparecer.
- Los overlays siguen forzando el redibujo con la versión actual; una versión
  vieja con overlay se descarta.
- `draw_now` mantiene su contrato: ignora el FPS, no la caché de versiones.
- El campo nuevo es aditivo en `--stats`; ningún consumidor existente se rompe.
