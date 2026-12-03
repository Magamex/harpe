# 0135 — Filtro de salida

Fecha: 2026-12-03
Estado: implementado; verificado y commiteado en `99f15aa`

## Contexto

Un agente puede imprimir cientos de líneas con repeticiones, blancos y líneas
largas; leerlas en el scrollback del mux es lento. El FODA 5.6 pidió un filtro,
pero filtrar el flujo del PTY en vivo cambiaría lo que ve el agente y el
emulador. La pieza se limitó a una lectura bajo demanda del scrollback del panel
enfocado: no toca el stream, el render en vivo ni `session.list`.

## Decisión

1. **Sólo lectura, sin streaming.** `output.rs` lee la ventana reciente del
   emulador del panel enfocado del tab activo. `r` es explícito; no hay
   suscripción ni filtro continuo.
2. **Ventana acotada:** 2.000 líneas y 256 KB, con los bytes como límite que
   manda. Se recortan las líneas vacías del final y se conservan las intermedias.
   Si la ventana no alcanza todo el scrollback, `truncated` lo indica y el aviso
   dice `ventana: N de M líneas`.
3. **Filtro por línea, sin ANSI:** el emulador ya resolvió los escapes. Se
   colapsan blancos repetidos, los runs idénticos se resumen como `[xN]`, las
   líneas más anchas que el ancho se cortan con `…` y los espacios finales se
   quitan sólo en el modo filtrado. Sin regex ni heurísticas de contenido.
4. **Estadísticas:** `Stats` cuenta `lines_in/out`, `blanks_omitted`,
   `dupes_merged`, `long_cut` y bytes. El pie filtrado es compacto, por ejemplo
   `filtrado · 278/300 · 16 dup · 6 blancos · 1 recorte`; el crudo dice
   `crudo · N líneas`. El pie fijo `la salida puede contener secretos` no se
   quita.
5. **`Prefijo+O`** sobre el panel enfocado, sin otro overlay: `t` alterna
   filtrada y cruda; `y` copia la ventana completa del modo actual
   (`copiado: filtrado`/`copiado: crudo`); `w` guarda la ventana **cruda** en
   `<profile_dir>/logs/<id8>.log` con `harpe_guard::backup`, temporal y rename;
   `r` relee; `j`/`k`, `PgUp`/`PgDn` y `g`/`G` navegan; `Esc`/`q` cierra. Al
   abrir muestra el final filtrado.
6. **Título y aviso:** ` salida · <label> ` con la etiqueta recortada por la cola
   y marca de corte. El log avisa
   `log crudo: .harpe\logs\<id8>.log (N líneas, X KB)` y mantiene la advertencia
   de secretos en el pie.
7. **Sin panel o muerto:** sin id no escribe y avisa `sin panel`; un panel muerto
   muestra `(sin sesión)` con el último frame, `r` es estable y no hay pánico.
   `.harpe/logs` queda excluido de candidatos y diff por `0127`.
8. **Backup no rotativo:** `harpe_guard::backup` conserva la primera copia tras
   varios `w`; es un límite conocido y no se cambia en esta pieza.

## Alcance explícito

- Una tecla nueva (`O`); sin `--json`, dependencias, daemon, protocolo ni modelo.
- No se filtra el flujo del PTY, el render en vivo, el emulador ni
  `session.list`: el panel en vivo sigue igual.
- Sin regex, configuración, perfiles, streaming, rotación, compresión ni
  historial de logs; sin filtro de secretos.
- Sólo el panel enfocado del tab activo, no otros tabs, `harpe agents` ni el
  visor.
- El log es siempre crudo: el filtro no altera lo que se guarda.

## Tests

- `crates/harpe-tui/src/output.rs`, unitarios 8/8: ventana y topes, filtro de
  blancos/duplicados/líneas largas, `[xN]`, stats, copia filtrada frente a cruda,
  aviso de ventana y log crudo.
- `crates/harpe-tui/tests/output.rs` NUEVO, 5/5: log crudo exacto sin `[x` ni
  `…`, backup, copia filtrada frente a cruda, sin id o muerto, y topes.
- La lib de `harpe-tui` pasa a 123/123 y `keys_cli` sigue en 3/3.
- `verify-all` pasa de 124 a 125 targets y queda en verde.

## Verificación (Windows, 2026-12-03)

- PTY real: 300 líneas con duplicados, blancos y una línea larga; apertura en el
  final filtrado, `t` alterna, `y` copia el contenido del modo actual, `w`
  escribe el crudo y deja backup, un ticker más `r` refresca, panel muerto sin
  pánico, 80 y 118 columnas, y las guardas de overlay.
- El panel en vivo siguió sin filtrar durante toda la prueba.
- `verify-all` 125/125; `fmt`, `clippy -D warnings` y `build --release` en verde.

## Consecuencias

- Leer una salida ruidosa deja de ser un recorrido manual, sin cambiar lo que el
  agente ve ni lo que el emulador conserva.
- El filtro es reversible (`t`) y explícito (`r`); el pie muestra qué se omitió.
- La copia respeta el modo visible, y el log guarda siempre el crudo, que es lo
  que sirve para depurar.
- La advertencia de secretos queda fija y el backup no rota: exportar varias
  veces no conserva todas las versiones.
- El filtro en vivo, con reglas configurables o con streaming, sería otra
  decisión.
