# 0053 — Ayuda de atajos en el mux

Fecha: 2026-11-29
Estado: implementado; verificado en PTY real; pendiente de revisión humana

## Contexto

El mux ya acumula atajos de foco, layouts, tabs, workspaces, búsqueda (`0051`),
copia (`0052`), perfil, prompt, guardado de layout y salida. Estar disponibles
en el código no basta si hay que recordarlos. La ayuda cerraba el orden acordado
después de la búsqueda y la copia, para que la tabla incluyera las teclas nuevas.

## Decisión

1. **Una sola entrada.** `Prefijo+?` abre un modal acotado sobre el mux.
   Cualquier tecla lo cierra, incluida `?`; `Esc` y `q` no tienen trato especial.
   `Ctrl+Shift+Q` se comprueba antes y sigue desadjuntando con el modal abierto.
2. **Tabla fija y corta.** `harpe-tui::help` contiene 21 líneas repartidas en
   cuatro secciones —paneles, tabs/workspaces, vista y salida— con un tope de
   64 caracteres por línea. No se lee ningún archivo ni estado del panel: la
   tabla no contiene ids, notas, rutas ni hashes.
3. **Prefijo real.** `Prefix::label()` deriva `Ctrl+B`, `Alt+X`, etc. del prefijo
   configurado en `harpe mux --prefix`. El título y la primera línea muestran
   ese valor, así que la ayuda nunca anuncia un chord que esa ejecución no
   acepta. El resto de atajos del prefijo siguen intactos: `?` no roba `/`, `v`,
   `n`, `s` ni `d`.
4. **Geometría acotada.** El panel se centra con un máximo de 64 columnas y 23
   filas, incluidos bordes, y se recorta a la terminal disponible. Cada fila se
   recorta por caracteres con `…` y sin saltos de línea: en una terminal de 3x2
   el modal cabe y no derrama sobre los paneles.
5. **Modal de vista, no de modo.** Abrir la ayuda cierra búsqueda y copia; el
   ratón y los pegados se descartan mientras está abierta, y el cursor del panel
   no se dibuja. La primera tecla después de abrirla se consume: no llega al
   PTY ni a un panel delegado. Al cerrar, el foco y el layout siguen donde
   estaban.
6. **Disponible en `--plain`.** Es ayuda de teclado, no estado del agente: se
   muestra igual en modo tmux puro y no añade marcadores al título de los
   paneles. No hay persistencia: reconectar empieza sin modal abierto.
7. **Sin piezas nuevas.** Sin daemon, protocolo, hooks, configuración global,
   escritura, dependencias ni llamada a modelo. El visor de `harpe attach` y la
   barra lateral de `harpe agents` quedan fuera de este slice.

## Interfaz

```text
Prefijo+?          # abre la ayuda sobre el mux
cualquier tecla    # cierra la ayuda; la tecla no llega al PTY
Ctrl+Shift+Q       # desadjunta aunque la ayuda esté abierta
ayuda · Ctrl+B+?   # título del modal con el prefijo de esta ejecución
```

## Alcance explícito

- No sustituye a `harpe --help`: ésa documenta la CLI, ésta documenta el mux
  ya arrancado.
- No edita atajos ni guarda preferencias; el prefijo se lee del argumento actual.
- No muestra salida del agente, estado del detector ni contenido de archivos.
- No desplaza ni pagina la tabla: cabe entera en el tope declarado y se recorta
  en terminales pequeñas.
- No incluye todavía los atajos del visor adjunto ni de la barra lateral.

## Tests

- `crates/harpe-tui/tests/help_overlay.rs`: 6 contratos — etiqueta del prefijo
  configurado y mapeo de `?` sin robar otros atajos, tabla acotada que nombra
  todos los modos, sustitución del prefijo, geometría en terminal grande,
  pequeña y diminuta, recorte por frontera de carácter sin newlines, y cierre
  por tecla con el chord de salida intacto.

## Verificación (Windows, 2026-11-29)

- Tests primero: el contrato falló con `unresolved import harpe_tui::help`,
  `Prefix::label` y `MuxAction::ShowHelp` ausentes antes de la implementación.
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
  -D warnings`, `target/verify-all.ps1` (`OK targets: 91`, `Failed targets: 0`)
  y `cargo build --release`: en verde.
- Comprobación interactiva en un daemon privado y un PTY de Orca con un
  PowerShell interactivo como hijo:
  - `Ctrl+B`, `?` abrió el modal `ayuda · Ctrl+B+?` con las cuatro secciones y
    `Prefijo Ctrl+B · ? esta ayuda`; se vieron `/`, `] · [`, `v · y · Esc`,
    `f`, `P`, `s`, `g` y `Ctrl+Shift+Q`.
  - Una sola tecla `z` cerró el modal con el aviso `ayuda cerrada` y **no**
    apareció en el prompt del hijo; la tecla `z` siguiente sí apareció como
    `PS C:\Users\mange> z`, así que el paso al PTY sigue funcionando.
  - Tras cerrar, `Ctrl+B`, `/` abrió la barra de búsqueda (`/  ?0`): la ayuda no
    deja modos colgados.
  - Con `harpe mux --prefix ctrl-a --plain`, `Ctrl+A`, `?` mostró
    `ayuda · Ctrl+A+?` y `Prefijo Ctrl+A · ? esta ayuda`, sin marcador `p:...`
    ni icono de estado en el título del panel.
  - La CLI de Orca no permite sintetizar modificadores en `terminal send`;
    `Ctrl+Shift+Q` se cubre con el contrato `is_detach_chord` y con la
    comprobación del orden de ramas en el bucle, no con un envío sintético.
- Terminales cerradas y daemon privado apagado; sin pushes.

## Consecuencias

- Las teclas del mux se pueden consultar sin salir de él ni acordarse de la
  bandera `--prefix` usada al arrancar.
- La ayuda es una vista: consume la tecla que la cierra, pero no cambia el estado
  del panel, del daemon ni de los archivos.
- Al añadir un atajo nuevo, la tabla y su contrato son el único sitio que hay
  que actualizar para que la ayuda siga siendo verdad.
