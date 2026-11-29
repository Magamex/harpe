# 0050 — Avisos de decisión en el mux

Fecha: 2026-11-29
Estado: implementado y verificado en PTY real; pendiente de revisión humana

## Contexto

`harpe agents` ya avisaba por flanco cuando un agente entraba en
`necesita decisión` (`0009`, `0019`) y el mux ya mostraba `p:decidir` en el
título (`0032`). Pero dentro del multiplexor no había aviso: una persona con
varias pestañas podía dejar un prompt de permiso esperando sin enterarse. Este
slice lleva ese flanco al mux usando el `session.list` que ya se polléa cada
segundo, sin daemon ni protocolo nuevos.

## Decisión

1. **Un flanco, un aviso.** `harpe-tui::notices::DecisionNotices` recuerda qué
   paneles estaban bloqueados. Un panel se considera bloqueado si el detector
   publica `needs_decision` **o** si su paso derivado es `Decide` (la decisión
   de archivos ya viene filtrada por el perfil de ese panel). Pollar dos veces
   no avisa dos veces; salir y volver a entrar sí es un flanco nuevo.
2. **Sólo paneles del mux.** La observación se limita a los ids que tienen
   panel en algún workspace/tab, incluidos los ocultos. Una sesión bloqueada
   fuera del mux no page ni deja un aviso colgado.
3. **Texto acotado con id corto.** La barra superior muestra
   `! <etiqueta> <id8> +N`, con un máximo de 30 caracteres, ocho avisos como
   tope y orden estable por id. No cruzan notas, rutas, hashes ni tokens. Si
   hay más avisos que sitio, se conservan los más antiguos.
4. **Salto con `Prefijo+g`.** El atajo toma el aviso más viejo, busca su panel
   en todos los workspaces y tabs, selecciona ese tab, enfoca el panel y
   readjunta sólo ese tab. Los avisos caducados de paneles ya idos se descartan
   sin ruido. Con la cola vacía se lee `sin avisos pendientes`.
5. **`--plain` calla los avisos.** El modo tmux puro sigue igual que en `0014`
   y `0040`: no muestra el aviso ni el paso, y `Prefijo+g` responde
   `avisos ocultos en --plain` sin mover el foco. El perfil por panel no silencia
   una decisión del detector; el perfil `off` sí evita la decisión de archivos,
   igual que en la barra lateral.
6. **Nada persistente.** Sin daemon, protocolo, hooks, configuración global,
   escritura ni llamada a modelo. La cola vive sólo en memoria mientras corre
   el mux.

## Interfaz

```text
Prefijo+g          # enfoca el panel con el aviso más antiguo
! <etiqueta> <id8> # aviso en la barra superior, hasta 4 segundos
+N                 # avisos pendientes además del que se nombra
```

## Alcance explícito

- No cambia el detector, el estado del daemon ni `session.list`.
- No crea paneles, no mata sesiones y no escribe `.harpe`.
- No sustituye a `harpe agents`: la barra lateral mantiene su propia cola y su
  detalle; aquí sólo se añade la vista del multiplexor.
- La rueda, el layout guardado y el prompt compuesto conservan sus atajos.

## Tests

- `crates/harpe-tui/tests/decision_notices.rs`: 8 contratos nuevos — flanco
  único, ida y vuelta, decisión de archivos, sesión fuera del mux, panel muerto,
  tope y orden estable, texto acotado con id corto, salto entre tabs/workspaces
  y mapeo de `Prefijo+g` sin comer una `g` suelta.
- Regresión de `crates/harpe-tui/tests/mux.rs` y del resto del workspace.

## Verificación (Windows, 2026-11-29)

- Tests primero: los contratos se escribieron antes de `notices.rs`, del
  método `Workspaces::focus_session` y del cableado en `mux_run.rs`.
- `cargo fmt --all -- --check` tras formatear, `cargo clippy --workspace
  --all-targets -- -D warnings`, `cargo test` por target (`OK targets: 86`,
  `Failed targets: 0`) y `cargo build --release`: en verde. El verificador por
  target reintenta los `LNK1104` transitorios del linker de Windows.
- Comprobación interactiva en un daemon privado, tres PTYs vivos y el mux en un
  PTY de Orca, con `.harpe/tasks` aislado bajo `target/notice-check`:
  - al arrancar con tres decisiones pendientes, la barra mostró
    `! <id8> +2` y los tres títulos acabaron en `p:decidir`;
  - `Prefijo+g` saltó de `ws1/a` a `ws2/c`, luego a `ws1/a` y luego a `ws1/b`,
    cambiando tab, workspace, foco y panel adjunto en cada paso;
  - al agotar la cola, la barra pasó a `sin avisos pendientes`;
  - con `--plain` no apareció ningún aviso ni marker `p:decidir`, y
    `Prefijo+g` mostró `avisos ocultos en --plain` sin mover el foco.
- El daemon privado se apagó y los terminales temporales se cerraron; no quedan
  procesos `harpe` ni artefactos fuera de `target/`. Sin push.

## Consecuencias

- Un prompt que queda esperando se ve dentro del mux y se alcanza con una tecla,
  aunque esté en otro workspace.
- Los avisos son pistas, no decisiones: nadie responde al agente ni ejecuta el
  paso; la persona sigue eligiendo.
- La cola es memoria volátil: reconectar el mux vuelve a anunciar lo que siga
  bloqueado, igual que hacía `harpe agents`.
