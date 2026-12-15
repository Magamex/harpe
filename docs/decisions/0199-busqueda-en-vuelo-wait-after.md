# 0199 — Búsqueda en vuelo y esperas después de las teclas

Fecha: 2026-12-14
Estado: implementado; commiteado en `581aa4b` + `ca8359c` + `0672252`; ampliado en 0.38 (`d69c215`)

Base: `c1bb8da` (0.35.0 publicada).

## Contexto

`home_search_clears_when_the_project_changes` falló tres veces en Ubuntu en
commits que sólo tocaban docs (0.32, 0.33 y 0.34). No era el entorno: el
Explorador encontró dos carreras distintas, una en el producto y una en el
harness que lo prueba.

1. **Producto.** `runSearch` (`home.js`) pintaba la respuesta de `/api/search`
   sin comprobar nada. Si el usuario cambiaba de proyecto o apretaba `Esc`
   mientras la respuesta viajaba, la respuesta llegaba después y volvía a mostrar
   resultados del proyecto anterior: exactamente lo que la decisión 0190 prohíbe.
2. **Harness.** `browser check` no esperaba entre `--press` y `--click-after`. Al
   crecer `#search-results` sobre el árbol, el botón de destino se desplazaba y el
   clic caía en otro lado; la fila `click` marcaba `ok` igual y el fallo aparecía
   recién en los `--expect-*`.

## Decisión

### 1. Guarda de la búsqueda: secuencia + proyecto + texto

`runSearch` toma `const seq = ++searchSeq` y captura el proyecto y el texto
**antes** del `await`. Al volver, y también en el `catch`, sólo pinta si
`shouldPaintSearch(seq, searchSeq, project.id, active?.id, q, searchInput.value.trim())`:
la petición es la última, el proyecto sigue siendo el activo y el campo conserva
el texto que se buscó. Cualquier otra cosa se descarta sin tocar el panel.

`clearSearch` incrementa `searchSeq` y lo llaman `Esc` (en el campo y en la lista
de resultados) y el cambio de proyecto cuando el proyecto activo cambia de
verdad. Dos Enter seguidos dejan ganar al último por la secuencia.

La 0.38 suma un listener de `input` en la caja: al editar el texto después de
Enter incrementa `searchSeq`, oculta los resultados o el «buscando…» y limpia el
panel, sin tocar `searchInput.value` y sin lanzar una búsqueda nueva (sigue
haciendo falta Enter). Así lo que estaba en vuelo se invalida en el acto y no
queda el indicador de una búsqueda abandonada.

La comparación del texto al pintar se mantiene como segunda guarda: el listener
de `input` cubre el teclado, y `shouldPaintSearch` cubre además los cambios
programáticos del valor y la carrera entre dos búsquedas (dos Enter, una respuesta
que llega después de la otra). `clearSearch` sigue igual.

### 2. Por qué no hay unitario de JS

`home.js` es la página servida, sin módulo ni harness de Node (el de
`avisos.js` existe porque ese archivo se extrajo justamente para poder probarlo).
Simular la respuesta tardía requiere retener `/api/search`, algo que el sandbox de
`home_ui` no puede hacer: la página pide contra un `serve` real y el test no tiene
un punto para demorar la respuesta. La guarda se validó a mano con CDP reteniendo
`/api/search` y cambiando de proyecto o apretando `Esc` antes de soltarla; el test
automatizado cubre el escenario del flake (Enter, resultados visibles, clic en
otro proyecto, lista limpia), no la respuesta tardía. Queda como límite conocido.

### 3. Esperas después de las teclas en `browser check`

Se suman `--wait-after-selector` y `--wait-after-text` (repetibles). Corren
después de `presses` y antes de `clicks_after`, es decir en el orden real de la
interacción:

```text
navegación → --wait-selector/--wait-text → --click → --press
           → --wait-after-selector/--wait-after-text → --click-after → --expect-*
```

Cada espera deja su fila de evidencia (`wait-after-selector`/`wait-after-text`) y
un fallo se reporta. Son aditivos: sin los flags no se agrega ninguna fila ni
cambia el comportamiento de 0.35. Las esperas viejas siguen corriendo antes de
interactuar; no se reinterpretó su contrato.

La diferencia importa: antes no había forma de decir “esperá lo que produce la
tecla, y recién después hacé el clic”. El `--click-after` ya espera a que el
elemento exista, pero si el layout se mueve entre la espera y el clic, el punto
calculado queda viejo. La espera explícita deja el árbol estable antes de calcular
el punto.

### 4. Test del flake sin relajar expects

`home_search_clears_when_the_project_changes` agrega
`--wait-after-selector "#search-results .search-line"` después del Enter y antes
de `--click-after`. Los dos `--expect-*` (`#search-results[hidden]` y el texto que
queda en el árbol) siguen idénticos: el test sigue probando que se limpian
resultados **con contenido**, ahora con la lista ya pintada. Se corrió 20 veces en
Windows sin fallas; la confirmación final en Ubuntu la da el CI.

## Alcance

- Una guarda en `home.js`, dos flags de `browser check`, su ejecución y filas de
  evidencia, y el test del flake sincronizado.
- Sin cambios en `serve`, `/api/search`, el formato de la evidencia, `PROTOCOL`,
  layout/ratios ni `Cargo.toml`.
- Fuera de alcance: buscar en vivo por tecla, cancelar la request en vuelo y un
  harness de JS para la página.

## Tests y verificación (Windows, 2026-12-14)

- `browser`: `--wait-after-selector` y `--wait-after-text` quedan entre `press` y
  `click` en la evidencia, el clic llega al elemento correcto y sin los flags no
  aparece ninguna fila `wait-after-*`.
- `home_ui`: el caso del flake espera los resultados tras el Enter, cambia de
  proyecto con clic y verifica que la lista se limpia; los `--expect-*` no
  cambiaron. La 0.38 suma
  `home_search_edit_hides_results_and_invalidates_in_flight`: editar después de
  Enter oculta resultados y «buscando…» y no deja líneas atrás.
- Loop de 20 corridas del caso del flake en Windows sin fallas; la confirmación
  en Ubuntu queda en el CI.
- Validación manual con CDP de la respuesta tardía: proyecto cambiado o `Esc`
  antes de la respuesta ya no repinta resultados viejos.

## Consecuencias

- La búsqueda es honesta bajo carrera: nunca muestra resultados de otro proyecto
  ni de otro texto.
- El harness puede expresar “esto aparece después de la tecla” y deja de depender
  de que el clic caiga bien por suerte.
- El flake se ataca en las dos puntas: el producto ya no repinta tarde y el test
  ya no clickea antes de tiempo.

## Límites

- **La respuesta tardía no tiene test automatizado.** Se validó a mano con CDP;
  `home_ui` no puede retener `/api/search`. La edición posterior a Enter sí tiene
  test desde 0.38.
- **«buscando…» tras editar: resuelto en 0.38.** El listener de `input` oculta el
  indicador y los resultados en el acto; ya no queda el cartel de una búsqueda
  abandonada hasta el próximo Enter.
- **`/slow` como primer chequeo.** Usarlo como primera navegación del proceso
  podía perder `Page.loadEventFired` (artefacto del harness). 0.39 agrega un
  reintento acotado de `Page.navigate` y un fallback por `document.readyState`;
  ver `docs/decisions/0201`.
- **Sin cancelación real.** La request vieja se descarta al volver, no se aborta;
  el costo es una respuesta que se ignora.
- **La guarda es de la página.** Un cliente que llame `/api/search` por su cuenta
  sigue recibiendo lo que pida: el servidor no conoce el proyecto activo del
  navegador.
