# 0156 — Diff, bandeja y routing en la web (0.3b)

Fecha: 2026-12-04
Estado: implementado; verificado con 147/147

## Contexto

La 0.3a abrió el shell web de sólo lectura con sesiones, layout y el flujo ODD/RDD
con acuse. El roadmap de 1.0 dejó para 0.3b lo que faltaba para que la página sea
útil en el día a día: **saber qué cambió**, **qué necesita una persona** y **qué
rol conviene**, sin abrir la TUI. La fase 0.3 cierra con esta pieza.

Como en 0.3a, nada escribe, nada llama a un modelo y nada ejecuta un paso. El
servidor sigue siendo un cliente de control del daemon.

## Decisión

1. **Un solo slice (147).** Diff, bandeja y routing comparten la misma capa de
   caché y el mismo presupuesto de tiempo; separarlos obligaba a duplicar ambos
   y a publicar una release con una parte sin la otra.
2. **Diff resumido sin parches.** `serve/diff.rs` corre `git status --porcelain=v1
   --untracked-files=all` y `git diff HEAD --numstat`, nunca `collect`: el costo
   es de kilobytes, no del parche de 512 KB. Devuelve `files`, `added`,
   `removed`, `untracked`, `binary`, `truncated`, `available` y un `error`
   acotado. No viajan rutas, parches ni previews.
   - Git corre con `--no-optional-locks` y `GIT_OPTIONAL_LOCKS=0`, más
     `--no-color`, `--no-ext-diff` y `--no-textconv`: consultar no refresca el
     índice ni ejecuta conversores.
   - Un repo **sin commits** no es un error: se suman `git diff --numstat` y
     `git diff --cached --numstat`, y se cuentan los no rastreados.
   - Sólo es `available:false` si no hay git, no es un repositorio o falla de
     verdad.
   - Tope de 200 archivos y 5.000 no rastreados; al superarlos, `truncated:true`.
3. **Caché compartida, no por request.** `PanelDiff` guarda el resumen por repo
   con TTL de 5 s y 16 entradas (expulsa la más vieja); `SizeCache` hace lo mismo
   con el tamaño de tarea. Las cachés de review, diff, tamaños y edades viven en
   el `App` del servidor, así que el polling de 1,5 s **no vuelve a correr git**:
   sólo el primer request de cada repo y cada vencimiento de TTL.
4. **Bandeja honesta.** `inbox[]` con `id`, `id8`, `label`, `reasons`
   (`permiso`, `error`, `cerrado`), `workspace`/`tab` (null si la sesión no está
   en el layout) y `age_ms`. `cerrado` sólo aplica a delegados. **No hay colas**
   ni última línea: viven en la memoria del mux y no se persisten; la página lo
   dice (`bandeja del server (sin colas)`) en vez de fingirlas.
   - `age_ms` mide desde que **el servidor** vio por primera vez la condición
     actual (`state|needs_decision`). La primera observación es `null` (`sin
     edad`); un cambio de condición reinicia la cuenta; las sesiones muertas se
     podan.
   - `pending` pasa a contar la bandeja, no sólo `needs_decision`.
5. **Routing sin endpoint.** `serve/routing.rs` reusa `routing::plan` (la misma
   tabla de `e`) y serializa rol, nivel, tamaño y proveedor (`kind`, `model`,
   `class`), con `same_model` y `note`. El `endpoint` no cruza: para la web
   alcanza con la clase. `provider:null` se muestra `sin proveedor`; un
   `providers.json` inválido no rompe el JSON.
6. **Presupuesto explícito.** Un deadline de 900 ms por request; una sección que
   empieza después de 700 ms se omite y el estado sale `partial:true` con
   `partial_reason` (`tiempo` o `tope`). Se mantienen 50 sesiones y 128 KB; con
   el JSON al límite se recorta primero el `routing` de la cola y después el
   `diff`, nunca una sesión por debajo de 50 ni el JSON.
   - Límite conocido: un git ya lanzado no se interrumpe, así que el request
     puede pasarse de 900 ms y marcarse `parcial (tiempo)`.
7. **Contrato aditivo.** Sigue `harpe-web/v1` con `diff`, `routing`, `inbox`,
   `partial` y `partial_reason`. La página viaja embebida con el servidor, así
   que ambos coinciden; un consumidor externo ignora lo que no conoce.
8. **UI.** Tabla `estado · panel · flujo · siguiente · diff · routing · acuse`:
   `+42 −7 · 3 archivos`, `sin diff`, `sin lectura` (motivo en el `title`),
   `reviewer · llamacpp/qwen-32b` o `worker · sin proveedor`. Bloque
   `Pendientes · bandeja del server (sin colas)` con `hace 12s`/`sin edad` y
   `aria-live` sólo en el contador; tarjetas bajo 720 px; `noscript` con enlace
   al JSON; sin estilos ni scripts inline, sin CDN.

## Verificación

- `fmt`, `clippy -D warnings` y `build --release` limpios.
- 12 unitarios de `tests/web.rs` (diff real con repo temporal, HEAD unborn, no
  repo, caché compartida entre builds, routing con y sin roles, endpoint
  ausente, bandeja con lugares y edades, deadline vencido, topes, JSON sin
  rutas) y 11 de `tests/serve.rs`, incluido un GET real con sesión viva.
- `target/verify-all.ps1`: **147/147**.
- Con daemon y repo real: `/api/state` trae `diff` con `added/removed`, `inbox`
  con `age_ms` creciendo entre polls y `routing` con `worker · sin proveedor`
  cuando no hay declaración; el hash del proyecto y de `.git/index` no cambia
  tras varias rondas.
- Revisión a ojo en navegador: 1280/1920 y 390 px, sin JS y sin daemon.

## Consecuencias

- La fase 0.3 queda completa: el shell web muestra sesiones, flujo, acuse, diff,
  bandeja y routing, todo de sólo lectura.
- El poll típico no ejecuta git: la caché es del servidor y sobrevive entre
  requests.
- Quedan fuera, a propósito: terminal/WebSocket, navegador/CDP, escritura,
  control de sesiones, colas de la bandeja y edad de salida.
- El paquete de D2 sigue desactualizado; D1 debe reempaquetar con el árbol final.
- Siguiente: **0.4**, terminal web con xterm.js sobre el PTY y comandos
  guardados.

La 0.3b deja **36 piezas** y **147 targets**.
