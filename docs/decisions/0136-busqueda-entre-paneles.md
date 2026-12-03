# 0136 — Búsqueda entre paneles

Fecha: 2026-12-03
Estado: implementado; verificado y commiteado en `edda711`

## Contexto

`/` busca dentro del scrollback de un panel, uno por vez. Con un fan de dos o
tres paneles que ejecutan el mismo candidato, encontrar en cuál apareció una
palabra obliga a repetir la búsqueda panel por panel y recordar el resultado.

La pieza debía sumar una búsqueda del tab activo sin tocar el emulador, el render
ni el PTY, y sin reimplementar el plegado de líneas que ya resuelve
`Emulator::search`.

## Decisión

1. **`Prefijo+X` en el tab activo**, sólo sin otro overlay abierto (la guarda es
   la misma que la de `/` y el resto). No busca en tabs ocultos, `harpe agents`
   ni el visor.
2. **Reuso del emulador:** `cross_search.rs` no reimplementa el matching ni el
   plegado; llama a `Emulator::search`, que es literal, sensible a mayúsculas
   sólo en el sentido de que ignora la caja (case-insensitive) y cubre historial
   y pantalla. Los paneles sin `alive` no se buscan y el título cuenta sólo los
   buscados.
3. **Reparto justo y redistribución:** tope de 200 resultados. La base es
   `200/paneles` y el resto va a los primeros; el cupo que un panel no usa se
   redistribuye en orden de tab. Ejemplos: 300 y 4 resultados → `196/4`, total
   200 y `+104`; tres paneles con 100 cada uno → `67/67/66`, `+100`.
4. **Hit y línea:** `Hit { panel, label, line, column, text }`; `text` se recorta
   a 80 caracteres con `…`. `line` es la coordenada del emulador (puede ser
   negativa) y `display_line` la convierte a 1-based desde la línea más vieja.
   Varios hits de la misma línea se listan.
5. **UI:** título `buscar en el tab · N paneles` (singular `1 panel`); consulta de
   64 caracteres que recalcula al cambiar o con `r`; lista agrupada por panel
   (`fan1`, `fan2`) con `  línea N · texto`; pie
   `3 paneles · 200 resultados · +412`; vacío `sin resultados`.
6. **Salto:** `Enter` enfoca el panel con `focus_session` más `set_focus`, hace
   `scroll_to_line`, regenera el snapshot y cierra. Si el panel murió después del
   refresco, avisa `ese panel ya no está`, no cierra ni enfoca. `Esc`/`q` cierra
   sin mover foco ni scroll.
7. **Sin efectos laterales:** un solo panel funciona con `1 panel`; no hay
   streaming, historial, resaltado, copiar, enviar ni anotar sobre los
   resultados. `/` por panel sigue igual.

## Alcance explícito

- Una tecla nueva (`X`); sin `--json`, dependencias, daemon, protocolo ni modelo.
- Sólo el tab activo; sin tabs ocultos, `agents`, visor ni archivos.
- Sin regex, sin opción sensible a mayúsculas (`Aa`) ni búsqueda incremental.
- **Límite de líneas envueltas:** el emulador reporta coincidencias por su
  geometría; una línea lógica partida en varias filas puede repetir el hit, y
  `display_line` refleja esa numeración. No se deduplica ni se refluye acá.
- `Aa` queda pendiente porque la API actual del emulador no expone una búsqueda
  sensible a mayúsculas.

## Tests

- `crates/harpe-tui/src/cross_search.rs`, unitarios 6/6: reparto y
  redistribución, preview, `display_line`, mismo panel/línea, consulta vacía y
  tope.
- `crates/harpe-tui/tests/cross_search.rs` NUEVO, 4/4: dos paneles con hits,
  agrupación, salto con foco/scroll y panel cerrado.
- La lib de `harpe-tui` pasa a 129/129 y `keys_cli` sigue en 3/3.
- `verify-all` pasa de 125 a 126 targets y queda en verde.

## Verificación (Windows, 2026-12-03)

- PTY real: fan de 2, una palabra en uno y en ambos; agrupación por panel; `Enter`
  salta con foco y scroll; `Esc` no mueve; búsqueda case-insensitive; reparto
  `196/4`; un panel cerrado avisa y `r` lo saca; título singular; 80 y 118
  columnas; guardas de overlay.
- `verify-all` 126/126; `fmt`, `clippy -D warnings` y `build --release` en verde.

## Consecuencias

- Encontrar una palabra en el fan deja de ser una búsqueda por panel: una vista
  agrupa y el salto lleva a la línea exacta.
- El reparto acota la memoria y la lista, y la redistribución no desperdicia cupo
  cuando un panel tiene pocos hits.
- El emulador sigue siendo la única fuente de matching y de plegado: la pieza no
  inventa una segunda semántica de búsqueda.
- El límite de líneas envueltas y la falta de `Aa` quedan explícitos; resolverlos
  requiere cambios en la API del emulador, no en el mux.
- `/` por panel conserva su comportamiento y su costo.
