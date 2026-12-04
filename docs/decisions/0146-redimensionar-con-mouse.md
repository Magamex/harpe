# 0146 — Redimensionar con mouse

Fecha: 2026-12-04
Estado: implementado; verificado y commiteado en `ed4562c` y `12d8ef5`

## Contexto

El mux repartía el cuerpo del tab con layouts fijos y `Espacio` para cambiarlos,
pero no dejaba ajustar el ancho o el alto entre dos paneles. El roadmap A8 pedía
arrastrar el borde; no era un gesto chico: exigía un modelo de ratios que la
geometría entendiera, un gesto de ratón que no rompiera el foco ni el PTY, y una
persistencia que no invalidara el layout guardado.

Se hizo en dos slices: `126` (`ed4562c`) llevó los ratios a la geometría y `127`
(`12d8ef5`) agregó el arrastre y el sidecar.

## Decisión

### Modelo

1. **`Split { mode, widths, heights }`** y
   `compute_layout_with(mode, area, count, Option<&Split>)`. El reparto usa
   `floor(total * w / sum)` en `u64` y entrega el resto de a una celda a los
   primeros slots.
2. **Fallback a la geometría plana** si falta el split, el modo no coincide, el
   largo de pesos no corresponde, el eje no aplica y no está vacío, hay un peso 0
   o un slot queda en 0.
3. **Pesos por layout:** `even-*` usa `count` pesos; `main-*` sólo 2 (principal y
   resto); `tiled` no admite split. `compute_layout` queda como envoltorio con
   `None`.
4. Target nuevo: la suite pasa de 135 a 136 con `layout_split` 9/9.

### Gesto

5. **`Divider { axis, index, boundary }`** y `divider_at`/`divider_at_with`: la
   zona es de 2 celdas sobre los bordes internos y nunca el exterior. `even-*`
   ofrece todos los bordes; `main-*` sólo principal|resto; `tiled`, `count < 2` y
   el zoom no ofrecen ninguno.
6. **`MuxState.split: Option<Split>` por tab**; `rects` usa
   `compute_layout_with`. El split se descarta al agregar, quitar o mover
   paneles (`workspaces`, `retain_live`) y al cambiar de layout con `Espacio`.
7. **Arrastre:** `Down` sobre el borde no enfoca ni reenvía al panel; el umbral es
   de más de 2 celdas. Se mueve sólo el par por el delta y se **clampa a 1 celda
   por panel**. No se usa el mínimo 40/24 del PTY: con 40 filas los paneles ya son
   20/19 y el mínimo 24 dejaba el eje vertical muerto; con 62 columnas el 40
   mataba el horizontal. `pty_size` sigue anunciando 40×24 al hijo.
8. **El PTY no se redimensiona durante el drag**; al soltar, el loop redimensiona
   sólo los paneles cuyo tamaño cambió. `Up` sin activar el umbral enfoca el
   panel; cualquier tecla cancela un drag pendiente (por ejemplo, un `Up`
   perdido).
9. **Barra y avisos:** durante el drag la barra muestra `30/90` en el eje X y
   `alto 1/38` en el Y; al soltar, el aviso repite `layout: 30/90` o
   `alto 1/38`. La ayuda suma
   `arrastrar borde  redimensionar (no en tiled)`.
10. **Hover y drag** pintan 2 celdas con fondo cian. **Honestidad:** el Tester no
    pudo leer estilos con su terminal; el hover quedó verificado por código y
    compilación, no visualmente.

### Bug de render

11. La verificación encontró que el render usaba `visible_rects` sin split: el
    estado y el JSON cambiaban pero la geometría no. Se agregó
    `visible_rects_with(mode, area, count, split, zoom)` y el render lo usa; el
    contrato `visible_rects_with_honors_the_split_and_the_zoom` lo cubre.

### Persistencia

12. **Sidecar `mux-ratios.json`** junto a `mux-layout.json`, esquema
    `harpe-mux-ratios/v1`, con entradas
    `{workspace, tab, mode, widths, heights}` por nombres únicos del workspace.
    Es un sidecar porque `TabLayout` tiene `deny_unknown_fields`: un campo nuevo
    rompería la restauración con un binario viejo. El layout queda byte-idéntico.
13. **Guardar:** `s` + `y` escribe layout y ratios con guardrail y backup. Si los
    ratios fallan, el aviso es `layout guardado; ratios no: <causa>`; si falla el
    layout, `no se pudo guardar: <causa>`. Guardar `tabs: []` borra ratios
    viejos.
14. **Carga tolerante:** un archivo ilegible da `ratios ignorados: <causa>` y el
    mux abre; una entrada mala se descarta y las demás se aplican. Los ratios se
    aplican con `--restore-layout` después de podar sesiones muertas. El contrato
    `writing_ratios_leaves_the_layout_file_byte_identical` fija que el layout no
    cambia.

## Alcance explícito

- Sin tecla nueva (sólo ratón y el `s` existente); sin `--json`, dependencias,
  daemon, protocolo ni modelo.
- `tiled` no se arrastra; `main-*` mueve sólo principal|resto.
- Cambiar paneles o modo pierde los ratios; re-agregar el mismo panel no los
  revive. Un tab renombrado deja ratios huérfanos.
- Se puede dejar un panel de 1 celda; es reversible arrastrando de vuelta.
- Sin resize en vivo del PTY; los ratios sólo vuelven con el layout restaurado.
- En paneles angostos el título pierde el tamaño (preexistente).

## Tests

- `fmt`, `clippy -D warnings` y `build --release` limpios; `layout_mouse` 14/14,
  `layout_split` 9/9, `zoom` 5/5, lib de `harpe-tui` 186/186 y
  `verify-all` **137/137**.

## Verificación (Windows, 2026-12-04)

- PTY real a 120×40, dos paneles de 58×37 y borde en 60: arrastrar 61→31 deja
  30/90, barra `30/90`, aviso `layout: 30/90`, contenido y PTY al nuevo ancho.
  Vertical con 40 filas: 1/38 y vuelta. 62 columnas: 15/47.
  `main-horizontal`: principal 80→60, stack lateral intacto y el borde del stack
  no arrastra.
- Sin soltar durante 3 s, los tamaños 40×37 y 78×37 no cambian; al soltar,
  68×37 y 48×37. Un `Up` perdido más `x` cancela el drag, la tecla llega y no
  queda barra. `tiled` y zoom no arrastran.
- `s` + `y`, reapertura con `--restore-layout`: 21/18 recuperado, `mux-layout.json`
  intacto y un archivo corrupto no impide abrir.

## Consecuencias

- El espacio entre agentes se ajusta con el ratón, sin cambiar de layout ni
  cerrar paneles, y el mux sigue anunciando el mínimo 40×24 al PTY.
- El clamp a 1 evita que un layout se vuelva intocable por mínimos que no
  aplican a la vista; la vuelta es simétrica.
- Los ratios no contaminan el layout: un binario viejo puede restaurar el layout
  sin entender el sidecar.
- Un archivo de ratios roto no bloquea el arranque; se ignora con aviso.
- El hover queda pendiente de una verificación visual; el resto del gesto y la
  persistencia sí se probaron.
- `tiled` queda fuera y el zoom no arrastra: cambiarlos sería otra decisión.
