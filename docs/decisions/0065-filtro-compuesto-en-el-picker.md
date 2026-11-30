# 0065 — Filtro compuesto en el picker del mux

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `a47ee2d`

## Contexto

El picker del mux (`Prefijo+c` para un tab nuevo, `Prefijo+a` para agregar al
tab activo y el botón `[+] nuevo`) lista todas las sesiones adjuntables. Hasta
este slice sólo se podía recorrer con las flechas o `j`/`k`; con muchas sesiones
parecidas, encontrar «las que están verificando y tienen revisión alta» obligaba
a mirar la barra lateral y volver. Los campos ya existían: `0060`–`0064`
filtran la barra lateral con espacios como Y, prefijos declarados y needles
multi-palabra.

## Decisión

1. **Misma gramática, un solo parser.** La barra `/` del picker llama a
   `harpe_tui::agents::filter_indices`, la función que ya usa la barra lateral.
   Los espacios separan cláusulas unidas con Y; los seis prefijos son
   `estado:`, `flujo:`, `paso:`, `rev:`, `a:` y `d:`; el texto libre se agrupa
   como una sola frase; un prefijo desconocido como `foo:codex` sigue siendo
   literal; repetir un prefijo exige todas sus cláusulas; y las needles
   declaradas de `0064` (`flujo:necesita decision`, `rev:sin candidatos`,
   `a:sin anotaciones`, `d:sin delegaciones`, `d:no valió`) conservan su forma.
   No se añade un segundo intérprete que pueda divergir.
2. **Las filas llevan la evidencia ya derivada.** Al abrir el picker se arma
   una `AgentRow` por sesión con el estado del detector, `needs_decision`, el
   workflow derivado, el paso determinista, la revisión, las anotaciones y la
   traza. La revisión se observa una vez al abrir; anotaciones y traza se
   reutilizan de los watchers cacheados del bucle. Todo pasa por el perfil
   efectivo de cada panel, igual que los títulos. Notas, rutas, tokens y hashes
   nunca se copian a una fila: sólo cuentan las severidades, niveles y
   veredictos ya cribados.
3. **Only-visible.** Se dibujan únicamente las filas visibles; el cursor se
   mantiene dentro de la ventana de 12 filas y el ratón se mapea con la misma
   ventana. Las flechas recorren sólo lo visible y, con la barra abierta,
   `j`/`k` son texto de consulta, como en `0061`. `Enter` confirma sólo ids
   visibles; una selección explícita que la consulta esconde no se cuela. `Esc`
   cierra la barra y restaura todas las filas; un segundo `Esc` cancela el
   picker. Las teclas con Ctrl/Alt/Super no entran en la consulta y
   `Ctrl+Shift+Q` sigue reservado para desadjuntar.
4. **El pie muestra la consulta.** Con la barra abierta se lee
   `/consulta  ?i/n` y la ayuda de navegación; una consulta vacía informa
   `?1/n`, y `?0` aparece sólo cuando lo tecleado esconde todo. Si el overlay
   es estrecho, el pie suelta primero la ayuda y después la consulta, pero
   conserva `?i/n` para que el conteo nunca desaparezca. `--plain` sigue
   ocultando iconos y marcadores, pero el filtro es un control de cliente y
   sigue funcionando sobre los campos cribados: no imprime nada nuevo.
5. **La ayuda compartida nombra el picker.** `mux_help_lines` añade
   `en picker  / filtra; prefijos con espacio (Y)`, así que el overlay y
   `harpe keys --view mux` no pueden divergir. Sin daemon, protocolo, hooks,
   configuración global, escritura, dependencias ni llamada a modelo.

## Alcance explícito

- La consulta no se persiste: cada apertura del picker empieza limpia, igual
  que la barra lateral no guarda la suya entre ejecuciones.
- No hay OR, comillas ni escape nuevos; cualquier sintaxis adicional debe
  declararse y probarse como en `0064`.
- Las sesiones delegadas siguen necesitando `--token` para siquiera entrar en
  el picker; el filtro no relaja `attachable` ni expone tokens.
- El botón `[+] nuevo` y los atajos `c`/`a` comparten `open_picker`, así que
  todos muestran el mismo filtro y la misma evidencia.

## Tests

- `picker_filter.rs` nace con 10 contratos: `/` abre la barra y el espacio es
  texto; sólo lo visible se confirma; prefijos compuestos y evidencia filtran;
  las flechas recorren lo visible; una selección escondida no se confirma;
  `Esc` restaura todas las filas; la ventana sigue al cursor; `/` es texto
  literal una vez abierta la barra; las teclas modificadas no entran en la
  consulta; y el pie conserva `?i/n` al quedarse sin ancho.
- `agents_filter.rs` conserva sus 22 contratos al compartir `filter_indices`;
  `agents_help.rs` y `keys_cli.rs` comprueban la línea `en picker` y
  `prefijos con espacio (Y)` en la tabla común.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all.ps1` en verde (`OK targets: 102`,
  `Failed targets: 0`).

## Verificación (Windows, 2026-11-30)

- PTY real con un daemon privado, tres sesiones `cmd.exe` y un perfil mixto
  (proyecto `minimo`; paneles `equilibrado`, `equilibrado` y `off`), repositorio
  temporal con `auth.rs` modificado, `review-findings.json` con un hallazgo
  `alto` y otro `bajo`, y `delegations.jsonl` con un veredicto `valio`.
  Terminal de 120 columnas con tres paneles de 40.
- Con `Prefijo+c` abierto: `/rev:alto` → `?1/2` y sólo las dos sesiones
  `equilibrado`; `↓` → `?2/2`; `Esc` restauró las tres filas;
  `/rev:alto a:alto d:valio` → `?1/2` y `↓` → `?2/2`;
  `/foo:codex rev:alto` → `?1/1`; `/foo:codex rev:off` → `?0`.
- El overlay de ayuda mostró
  `en picker     / filtra; prefijos con espacio (Y)` y
  `harpe keys --view mux` imprimió la misma línea. `Prefijo+d` desadjuntó.
- La prueba en PTY encontró y corrigió un defecto: con la barra abierta,
  `Ctrl+B` se escribía como `b` en la consulta. Ahora las teclas modificadas
  se ignoran y el chord de desadjunte sigue teniendo prioridad. El daemon
  privado, la terminal de verificación y el directorio aislado bajo `target/`
  quedaron cerrados y borrados.

## Consecuencias

- Cualquier prefijo nuevo sigue declarándose una sola vez en
  `agents::declared_prefix` y resolviéndose en `agents::matches_filter`; el
  picker lo hereda sin tocar `picker.rs`.
- `PickerEntry` ahora contiene una `AgentRow` además de sus campos de
  presentación. `PickerEntry::new` sigue siendo el constructor para pruebas y
  para el picker sin evidencia; el mux rellena la fila al abrir.
- La ventana de filas vive en `Picker::window_start` y la comparten el
  renderizador y el hit-testing del ratón; si cambia el alto del overlay, ambos
  cambian a la vez. El pie se elige en `Picker::filter_footer`, que conserva
  `?i/n` cuando el ancho no alcanza.
- Las teclas con Ctrl/Alt/Super se ignoran dentro del picker. El chord de
  desadjunte se filtra en `mux_run` antes del overlay, como ya hacían la ayuda,
  la copia y la búsqueda, así que `Ctrl+Shift+Q` nunca se convierte en texto.
- `0065` no reescribe `0064`: la gramática compuesta sigue siendo la de la
  barra lateral y este slice sólo la lleva al picker.
