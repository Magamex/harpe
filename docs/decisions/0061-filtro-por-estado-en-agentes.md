# 0061 — Filtro por estado en la barra lateral de agentes

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `e7864f8`

## Contexto

El filtro literal de `0060` encuentra una sesión por id, etiqueta o comando,
pero no responde a las preguntas que el propio sidebar ya muestra: «¿quién
está esperando una decisión?», «¿quién pasó a verificación?» o «¿qué paso
toca?». Esos campos ya están derivados en `AgentRow` —el estado del detector,
el flujo de `harpe-workflow` y el paso determinista— y no hace falta preguntarle
nada al daemon para filtrar por ellos.

Además, la verificación en PTY real dejó visto un defecto de `0060`: la tabla
de teclas trataba `j` y `k` como navegación incluso con la barra abierta, así
que una consulta como `flujo:` perdía la `j`. Esta pieza corrige ese detalle.

## Decisión

1. **Tres prefijos declarados.** La consulta puede empezar por `estado:`,
   `flujo:` o `paso:`. El prefijo se compara sin distinción de mayúsculas y el
   resto es literal, case-insensitive y acotado a los mismos 64 caracteres de
   `0060`. Un prefijo no reconocido no se interpreta: la consulta completa
   sigue siendo texto libre sobre id, etiqueta y comando.
2. **`estado:` mira el detector, más un alias.** Compara `AgentRow::state`
   (`Working`, `Done`, `WaitingPermission`, …) y acepta `estado:bloqueado` como
   alias de `AgentRow::blocked()`, que ya une el permiso del PTY con la decisión
   derivada de archivos. No se consulta al daemon ni se cambia su estado.
3. **`flujo:` y `paso:` miran lo derivado.** `flujo:` compara la etiqueta de
   `WorkflowState`; `paso:` compara `NextKind::label()`. Se declara un único
   alias, `decision`/`decisión`, para llegar a `necesita decisión` sin tener que
   escribir la tilde. No se añaden sinónimos implícitos ni normalización de
   acentos: lo no declarado es texto literal.
4. **Con la barra abierta, navegan las flechas.** `j` y `k` son caracteres de la
   consulta; `↑`/`↓` recorren las filas visibles. Fuera de la barra, `j`/`k`
   siguen moviendo la selección como siempre. La ayuda y `harpe keys` lo dicen
   desde la misma tabla de `harpe-client::help`, así que no pueden divergir.
5. **La selección sigue siendo un id.** Cada poll vuelve a localizar la fila
   por su id antes de recalcular la visibilidad, también con consulta
   prefijada. `Esc` conserva la fila y restaura la lista completa; reabrir con
   `/` empieza limpio. Sin daemon, protocolo, hooks, configuración global,
   escritura, dependencias ni llamada a modelo.

## Alcance explícito

- Los prefijos filtran filas; no cambian el detector, el workflow, el perfil ni
  el contenido del detalle. `Enter` sigue siendo la única acción que adjunta.
- `estado:bloqueado` es un alias de lectura, no una confirmación de decisión:
  no emite notificaciones ni resuelve nada.
- El marcador `?i/n` y el tope de 64 caracteres son los de `0060`.
- La corrección de `j`/`k` cambia el contrato de `0060` sólo mientras la barra
  está abierta; las teclas de la vista normal no cambian.

## Tests

- `agents_filter.rs` pasa de 7 a 11 contratos. Los nuevos cubren `ESTADO:DONE`
  y `estado:bloqueado`, `flujo:verif`, `FLUJO:decision` y `paso:decidir`, un
  prefijo desconocido como texto libre, y la estabilidad del id con consulta
  prefijada ante un poll que reordena las filas. El contrato de tabla añade que
  `j`/`k` se escriben dentro de la barra y que sólo las flechas navegan.
- `agents_help.rs` y `keys_cli.rs` comprueban que la ayuda y el volcado nombran
  `estado:`, `flujo:`, `paso:` y el recorte con flechas. El límite de líneas de
  la ayuda sube de 12 a 13 y sigue entrando en una terminal de 12 filas.
- `verify-all.ps1`: `OK targets: 101`, `Failed targets: 0`. `fmt --check`,
  `clippy -D warnings` y `build --release` en verde.

## Verificación (Windows, 2026-11-30)

- Tests primero: los tres contratos nuevos fallaron antes de la implementación
  (`left: []`, `right: [1]`) porque la consulta prefijada se buscaba como texto
  libre. Al implementar los prefijos apareció el defecto de la `j`: en PTY,
  `flujo:decision` se mostraba como `/fluo:decision  ?0`. Se corrigió la tabla
  para que `j`/`k` sean texto con la barra abierta y se añadió el contrato.
- PTY real con un daemon privado, tres sesiones `cmd.exe` y un documento de
  tarea con `## Pendiente` → `decisión: elegir el siguiente paso`:
  `estado:done` mostró `?1/3`; `flujo:decision` mostró `?1/3` y el detalle
  `flujo: necesita decisión (decision_pending)`; `estado:bloqueado` y
  `paso:decidir` también mostraron `?1/3`, con `paso: decidir (decisión humana)`.
- Con `paso:decidir` abierto, `↓` pasó a `?2/3` y el detalle cambió a
  `dos-codex`; `Esc` cerró la barra y conservó esa fila. El daemon privado y la
  terminal de verificación quedaron cerrados.

## Consecuencias

- `AgentFilter::recompute` es ahora el único lugar donde se decide qué campo
  busca una consulta; cualquier nuevo campo buscable debe declararse aquí y en la
  ayuda, no en el bucle interactivo.
- `0060` sigue siendo el registro del filtro literal y `0061` el de los
  prefijos; la corrección de `j`/`k` se documenta aquí porque fue descubierta
  al verificar esta pieza.
- El alias `decision` es deliberadamente estrecho: si aparece una nueva
  etiqueta con tilde, se añade un alias declarado en vez de relajar la
  comparación para toda la consulta.
