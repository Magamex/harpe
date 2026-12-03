# 0126 — Comparación del fan

Fecha: 2026-12-02
Estado: implementado; verificado y commiteado en `059e20a`

## Contexto

`0123` agregó el fan-out: hasta tres worktrees hermanos con el mismo candidato,
abiertos en un tab `fan-<hash8>` para comparar resultados a ojo. `0125` agregó
el diff de un panel con `G`. Faltaba comparar los paneles del fan sin abrir el
diff de cada uno y recordar qué archivos cambiaron.

El refactor previo `bfbd04e` movió el overlay de `G` a `diff_overlay.rs`
(`DiffState`, `map_key`, `apply`, `title`, `render`) sin cambio visible, para que
`C` lo reutilice. `fan.rs` es la comparación pura: no ejecuta git ni escribe.

## Decisión

1. **Entrada y gate:** `Prefijo+C` abre la comparación sólo si el tab activo se
   llama `fan-<hash8>` y tiene 2 o más paneles, y no hay picker, ayuda, copia,
   historial, búsqueda, diff ni comparación abiertos. En otro tab avisa
   `comparar: este tab no es un fan`. La ayuda del mux y
   `harpe keys --view mux` muestran `G diff · C comparar`.
2. **Una entrada por panel:** un delegado usa `info.worktree`; un humano,
   `mux_cwd`. Los fallos se guardan por entrada, nunca tumban el overlay:
   `sin panel` si no hay sesión, `sin worktree` si el worktree desapareció y
   `no es un repositorio git` si no hay repo. Sin cambios, la vista queda vacía.
   La etiqueta es `fanN` si el basename termina en `-fan<N>`; si no,
   `<label o comando> <id8>`.
3. **Recolección secuencial al abrir:** git corre sólo al abrir y al `r`, no una
   vez por frame. El encabezado muestra `comparar: N paneles · <ms> ms`; sin
   polling.
4. **Modelo puro:** `fan.rs` expone `FanEntry`, `FanRow`,
   `Cell { Missing, Equal, Differs, Only }`, `compare`, `change_hash` y
   `summary`. `change_hash` es un `DefaultHasher` sobre el estado y las líneas
   `Add`/`Del`; ignora `Context`, `Hunk` y `Meta`. La clave es `DiffFile.path`
   (la ruta nueva del rename).
5. **Clasificación:** `Only` si la ruta está en un solo panel; `Equal` si todos
   los que la tienen comparten hash; `Differs` si hay dos o más hashes distintos.
   `summary` singulariza: `1 ruta solo en un panel · 1 difiere · 1 igual` o
   `0 rutas solo en un panel · 0 difieren · 3 iguales`.
6. **Lista:** una fila por panel como
   `fan1 · 4 archivos · +19 −2 · cambió` o `fan2 · sin worktree`; debajo, hasta
   12 rutas no iguales (`mod.txt · difiere`, `solo1.txt · solo en fan1`) o
   `sin diferencias`. Pie:
   `j/k panel · Enter/Tab diff · r refresca · Esc/q cierra`.
7. **Diff reusado:** `Enter`/`Tab` abre `diff_overlay` con `DiffState` y título
   `diff: fan2 · <worktree>`; la etiqueta se conserva y sólo se recorta la cola
   de la ruta. `Esc`/`Tab` vuelve a la lista, `q` cierra, `y` copia la ruta y el
   resto de teclas hace lo de `0125`; `r` no hace nada en este modo.
8. **Refresco y fallos:** `r` en la lista recollecta todos los paneles y
   actualiza conteos y tiempo. Si ningún panel resuelve, la lista muestra los
   motivos y `Esc` cierra. Sólo lectura: índice, `git status` y
   `git worktree list` quedan idénticos.

## Alcance explícito

- Una tecla nueva (`C`); sin `--json`, dependencias, daemon, protocolo ni modelo.
- Sin merge, sin escritura, sin enviar nada al agente y sin persistencia.
- Sin diff línea a línea entre paneles, sin exportar y sin anotaciones (eso es
  `0127`).
- Identificar el fan por el nombre del tab hace que renombrarlo desactive `C`.
- El overlay mide 64 columnas (`HELP_MAX_WIDTH`), así que el render no cambia
  entre 80, 118 y 143 columnas.
- Máximo 12 rutas en el resumen; el resto queda fuera de esa lista.

## Tests

- `crates/harpe-tui/src/fan.rs`, unitarios 5/5: clasificación, hash y resumen.
- `crates/harpe-tui/tests/fan_compare.rs` NUEVO, 6/6: difiere/missing, `Only` de
  un untracked, `Equal`, worktree borrado, no-git y etiquetas.
- `diff_view` sigue en 7/7 y `keys_cli` en 3/3 con `C comparar`.
- `verify-all` pasa de 116 a 117 targets y queda en verde.

## Verificación (Windows, 2026-12-02)

- PTY real: un tab normal avisa `comparar: este tab no es un fan`; un fan de 2
  abre con `225 ms`, las filas y el resumen se leen.
- `Enter`/`Tab` abren el diff, `Esc`/`Tab` vuelven, `q` cierra y `r` refresca.
- Un worktree borrado muestra `sin worktree`; un tab con humanos y sin git no
  rompe el overlay; 80 y 118 columnas quedan estables; `G` fuera de comparar
  sigue igual.
- Índice y `git status` idénticos antes y después.
- `verify-all` 117/117; `fmt`, `clippy -D warnings` y `build --release` en verde.

## Consecuencias

- Comparar el resultado de un fan deja de ser abrir varios diffs y recordar
  rutas: una tecla muestra qué cambió, qué difiere y qué está solo en un panel.
- La comparación es pura y barata: git se ejecuta al abrir o al refrescar, no por
  frame.
- El refactor `bfbd04e` deja un solo overlay de diff para `G` y `C`, y `0127`
  puede anotar y exportar sobre la misma base.
- El gate por nombre de tab es deliberado y barato; renombrar el fan lo
  desactiva hasta que se vuelva a nombrar.
- Los fallos por panel son visibles y no bloquean la vista completa; sin merge
  ni escritura, la decisión sigue siendo humana.
