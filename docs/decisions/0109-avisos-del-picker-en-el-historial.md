# 0109 — Avisos del picker en el historial

Fecha: 2026-12-02
Estado: implementado; verificado y commiteado en `8d0970a`

## Contexto

`0108` agregó `NoticeLog`: el toast sigue siendo el aviso actual y las últimas 20
entradas quedan para releer. Pero sólo ve lo que pasa por `set_notice`. Los
avisos del pie del inventario usan `Picker::set_inventory_notice`: el rechazo de
un panel vivo sin token, el error del motor al retirar, el `retirada:` del éxito,
el `copiado:` de la ruta y el `sin ruta; no se retira`. El toast queda debajo del
overlay, así que el operador no los ve al cerrar y tampoco están en `Avisos`.

## Decisión

1. **`NoticeEntry` gana origen.** `NoticeLog::push` (toast) guarda
   `origin: "mux"` y sigue actualizando el aviso actual; un nuevo
   `push_from(origin, text)` agrega sólo al historial, sin tocar el toast, y
   descarta un texto idéntico al de la entrada más nueva. `origin` es `"mux"` o
   `"picker"`; no hay más categorías.
2. **El mux refleja el pie del picker:** después de cada evento, si
   `inventory_notice` cambió respecto de `last_picker_notice`, se llama a
   `push_from("picker", texto)`; cuando el picker se cierra, el último texto ya
   quedó registrado y `last_picker_notice` se limpia. El picker no cambia su API
   ni sabe del historial.
3. **Sin duplicar el toast:** un mensaje ya presente en la entrada más nueva no
   se agrega; los avisos del mux siguen con `push` (repetirlos sí crea entradas,
   son eventos). El texto del pie no se convierte en toast.
4. **El historial muestra el origen:** la lista antepone `picker · ` sólo a las
   entradas del picker (las del mux se leen sin prefijo) y el detalle nombra
   `origen: picker` u `origen: mux`; `y` copia el texto del aviso, no el prefijo.
   El resto de `0108` no cambia.
5. **Sin tecla nueva, filtro ni persistencia.** Sin filtro (eso es `0111`), sin
   persistencia; toast y pie conservan su comportamiento.

## Alcance explícito

- Sólo se refleja el `inventory_notice`; los avisos que ya usan `set_notice` no se
  duplican ni cambian de origen.
- No se registra contenido de filas, handoff, notas ni tokens; sólo el texto del
  aviso, acotado como en `0108`.
- No se cambia el texto, el tiempo ni el formato del toast; no hay marcador en el
  toast.
- No se agrega búsqueda ni filtro; no hay historial persistente.
- Sin daemon, protocolo, modelo, hooks ni configuración global.
- La copia sigue siendo explícita con `y`; no se copia al cerrar el picker.

## Tests

- `crates/harpe-tui/src/history.rs` pasa de 42 a 43 (módulo de la lib) con
  `push_from_keeps_the_origin_and_does_not_replace_the_toast`:
  `push("copiado")` deja el toast; `push_from("picker", "no se retiró: …")`
  agrega con origen picker y NO cambia `current`; repetir el mismo texto no
  agrega; 25 entradas siguen dejando 20.
- `mux_run.rs` pasa de 43 a 44 con
  `mirror_picker_notice_pushes_changes_without_replacing_the_toast`: un cambio
  empuja con origen picker, el mismo texto no repite, un cambio nuevo empuja,
  `None` limpia el último y no borra el historial; el toast sigue siendo el aviso
  del mux.
- `picker_filter` 61, `keys_cli` 3, `help_overlay` 6, `delegated_panel` 5,
  `delegate` 24, `value` 7, `list` 5, `delegate_prune` 2 y `delegate_list` 3.
  `OK targets: 110`.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all` en verde.

## Verificación (Windows, 2026-12-02)

- Con el toast `sin avisos pendientes`, `b` sobre el panel vivo sin token → pie
  `panel vivo 98cec04e; usa harpe server retire …`; con el picker abierto, la
  fila 1 seguía con `sin avisos pendientes` (el pie no se volvió toast). Cerrado
  con `L`/`Esc`, `Ctrl+B h` → `Avisos · 2`: `picker · panel vivo …` y
  `sin avisos pendientes` (esta última sin prefijo).
- Un retiro fallido y una copia aparecen con `picker`; el detalle de la copia
  dice `origen: picker`; `y` copia `copiado: 61 bytes` sin el prefijo. El error
  de 132 caracteres (134 bytes UTF-8) empieza por `no se retiró:` y no por
  `picker`.
- El mismo texto por mux y por pie (`copiado: 36 bytes`) deja UNA sola entrada,
  sin prefijo y sin duplicar la más nueva.
- Las entradas del mux siguen sin prefijo; el detalle dice `origen: mux` u
  `origen: picker`; `Enter`/`i`/`y`/`Esc` funcionan como en `0108`.
- 29 avisos entre mux y picker → `Avisos · 20`; cerrar el picker no añade una
  entrada extra (8 + 1 del pie + cerrar = 9).

## Consecuencias

- Los avisos del pie del picker dejan de morir al cerrarlo: error de retiro,
  panel sin token, copia y refresco quedan en `Avisos` con su origen.
- El toast no cambia y no se duplica; el pie sigue siendo la confirmación
  inmediata mientras el overlay está abierto.
- El historial gana un marcador de origen mínimo; no hay categorías, filtros ni
  persistencia.
- El picker no gana dependencias del historial: el mux lo refleja desde afuera, y
  `0111` podrá filtrar sin tocar esta pieza.
