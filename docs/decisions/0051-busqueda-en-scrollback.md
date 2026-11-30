# 0051 — Búsqueda en scrollback desde el mux

Fecha: 2026-11-29
Estado: implementado; verificado en PTY real; pendiente de revisión humana

## Contexto

La rueda (`0049`) permite caminar el historial, pero con miles de líneas
encontrar un error sigue siendo a ciegas. El daemon ya guarda el scrollback y el
emulador ya conoce la cuadrícula completa; sólo faltaba una consulta acotada y
un salto al resultado. No hacía falta tocar el daemon ni el protocolo.

## Decisión

1. **Búsqueda literal, no regex.** `Emulator::search(query, limit)` recorre
   historial y pantalla en orden cronológico, une las filas que el backend marca
   como envueltas y devuelve `SearchMatch { line, column }` con `line` negativo
   para el scrollback. La comparación ignora mayúsculas sin activar caracteres
   especiales: `[fijo]` busca `[fijo]` y `.` busca un punto literal.
2. **Límites explícitos.** Como máximo 500 coincidencias por consulta, 64
   caracteres de consulta y 12 caracteres de marcador. La consulta vacía no
   busca. `scroll_to_line` lleva la línea al borde superior y la fija al
   historial realmente retenido.
3. **Coincidencias congeladas.** Teclear recalcula; `Enter`, `]` y `[` no.
   Así una salida nueva del hijo no mueve la selección bajo los pies. Cambiar de
   panel recalcula para ese panel; reabrir la barra empieza con consulta vacía.
4. **Atajos del prefijo.** `Prefijo+/` abre la barra; `Enter` salta y cierra;
   `Esc` cierra sin saltar y deja el viewport donde estaba; `Prefijo+]` y
   `Prefijo+[` avanzan o retroceden con vuelta al principio. `n` y `p` siguen
   siendo foco, y `g` sigue siendo el aviso de decisión (`0050`).
5. **Marcador de geometría.** El título del panel que posee la búsqueda lleva
   `?i/n`, o `?0` si la última consulta no tiene coincidencias. No es estado del
   agente: se muestra también en `--plain`, igual que `↕N`. Sin consulta no hay
   marcador.
6. **Salida siempre disponible.** `Ctrl+Shift+Q` se reconoce incluso con la
   barra abierta; la barra no puede atrapar al usuario.
7. **Nada persistente.** Sin daemon, protocolo, hooks, configuración global,
   escritura ni llamada a modelo. La consulta y las coincidencias viven sólo en
   memoria mientras corre el mux.

## Interfaz

```text
Prefijo+/          # abre la barra sobre el panel enfocado
Enter              # salta a la coincidencia y cierra
Esc                # cierra sin saltar
Prefijo+] / [      # siguiente / anterior, con vuelta
?i/n               # marcador en el título del panel dueño de la búsqueda
?0                 # la consulta no tiene coincidencias
/ancla  ?1/4       # barra inferior mientras se escribe
```

## Alcance explícito

- No resalta el texto en pantalla: sólo mueve el viewport.
- No guarda búsquedas ni historial de consultas en `.harpe`.
- No sustituye al scrollback del daemon: la búsqueda es del emulador cliente
  adjunto, igual que la rueda.
- No añade dependencias: la lógica es propia y vive detrás de la frontera de
  `harpe-emulator`.

## Tests

- `crates/harpe-emulator/tests/search.rs`: 5 contratos — historial y pantalla en
  orden, literal sin distinción de mayúsculas, tope de coincidencias, filas
  envueltas y salto a una línea del historial.
- `crates/harpe-tui/tests/scrollback_search.rs`: 6 contratos — mapeo de atajos
  sin robar `n`/`p`/`g`, chord de salida con la barra abierta, consulta acotada
  con `Backspace`, navegación con vuelta y recorte tras recargar, marcador
  acotado, y marcador ligado al panel que resiste `--plain`.

## Verificación (Windows, 2026-11-29)

- Tests primero: los contratos se escribieron antes de `search`, de
  `SearchState` y del cableado en `mux_run.rs`. El primer contrato falló por un
  dato mal formado (`\n` no vuelve a columna 0 en raw); se corrigió a `\r\n` sin
  relajar la aserción.
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
  -D warnings`, `target/verify-all.ps1` (`OK targets: 88`, `Failed targets: 0`)
  y `cargo build --release`: en verde.
- Comprobación interactiva en un daemon privado con 80 líneas emitidas **después**
  del attach (el attach del mux no replaya scrollback), en un PTY de Orca:
  - `Prefijo+/` + `ancla` mostró `/ancla  ?1/4` antes de saltar;
  - `Enter` dejó `?1/4` y `↕24` en el título y `ANCLA0` en la primera fila;
  - `Prefijo+]` pasó a `?2/4`, `↕4` y `ANCLA20`; `Prefijo+[` volvió a `?1/4`,
    `↕24` y `ANCLA0`;
  - `Esc` cerró la barra sin mover el viewport;
  - con `--plain` el marcador `?1/4` y `↕24` siguieron visibles, sin icono de
    estado ni `p:decidir`.
- Sin pushes. Los terminales temporales se cerraron y el daemon privado se apagó.

## Consecuencias

- Un mensaje enterrado en el histórico se alcanza con tres teclas sin salir del
  mux ni tocar el ratón.
- El marcador dice qué coincidencia está enfocada, pero no decide nada: el panel
  sigue mostrando el texto real y la persona elige qué hacer.
- La búsqueda es una vista: reconectar el mux la reinicia, igual que la rueda.
