# 0054 — Ayuda en las otras vistas

Fecha: 2026-11-29
Estado: implementado; verificado en PTY real; pendiente de revisión humana

## Contexto

La decisión `0053` cerró la ayuda del multiplexor y dejó fuera dos vistas que
también tienen atajos propios: la barra lateral de `harpe agents` y el visor
adjunto de `harpe server attach`. Sin ayuda en esas vistas, la tabla del mux no
basta: quien adjunta desde la barra lateral entra en un visor con otras teclas
(historial local, desadjunción) que no están documentadas en pantalla.

La geometría y el recorte ya estaban resueltos en `0053`, así que la pieza nueva
es compartir esa capa y dar a cada vista una tabla local, sin tocar el daemon ni
el protocolo.

## Decisión

1. **Dos entradas locales.** `?` abre la ayuda de `harpe agents` y `F1` abre la
   del visor adjunto. No hay un comando global ni un archivo de atajos: cada
   vista nombra sólo lo que ella hace. El visor del daemon y el de la CLI usan
   la misma función `attach_view_with_token`, así que ambos quedan cubiertos.
2. **Geometría compartida.** `harpe-client::help` posee `help_rect`, `fit_line`,
   el límite de 64 columnas y 23 filas, y `render_help_panel`. `harpe-tui` lo
   reexporta en lugar de duplicarlo. Las tablas tienen 8 y 9 líneas, ninguna
   supera 64 caracteres y el recorte respeta fronteras de carácter con `…`.
   No cruzan ids, notas, rutas, hashes, tokens ni contenido del repo.
3. **Barra lateral.** `render_dashboard_with_help` dibuja la tabla sobre el
   dashboard y `render_dashboard` conserva su firma para los demás llamadores.
   Con la ayuda abierta, `?`, `q`, `Esc`, `j`, `k` y `Enter` sólo cierran el
   overlay: no cambian la selección, no adjuntan ni salen del dashboard. El
   clic en la lista también se descarta. La primera tecla se consume.
4. **Visor.** `viewer_help_action` decide: `F1` alterna, cualquier otra tecla
   cierra y no llega al hijo. El chord de desadjunción se reporta como `Pass`
   para que el bucle existente lo vea antes que la ayuda; por eso
   `Ctrl+Shift+Q` sigue desadjuntando con el modal abierto. Pegado, ratón y
   foco se descartan mientras la ayuda está visible; el resize sigue activo.
5. **Un solo frame.** `Renderer::draw_if_changed_with_help` pinta el snapshot y
   el modal en el mismo `draw`. Abrir o cerrar la ayuda fuerza un redibujado
   aunque el PTY esté quieto, y el modal sobrevive a nueva salida del hijo
   mientras siga abierto. Sin cambio de snapshot ni de overlay, la caché de
   versiones y el tope de FPS siguen evitando frames.
6. **Sin estado persistente.** No hay marcador en títulos, ni archivo, ni
   preferencia: reconectar empieza sin ayuda. `harpe agents` no tiene modo
   `--plain` y el visor no filtra por perfil; esta ayuda es de vista, no de
   evidencia del agente.
7. **Sin piezas nuevas.** Sin daemon, protocolo, hooks, configuración global,
   escritura, dependencias ni llamada a modelo. El visor de replay offline y la
   vista de `harpe agents` sin '?' quedan como estaban.

## Interfaz

```text
harpe agents    ?      # abre o cierra la ayuda de la barra lateral
harpe server attach F1 # abre o cierra la ayuda del visor (ESC O P en terminals xterm)
cualquier tecla        # cierra el overlay; no llega al hijo ni cambia la vista
Ctrl+Shift+Q           # desadjunta aunque la ayuda del visor esté abierta
```

## Alcance explícito

- La tabla de la barra lateral no menciona los atajos del mux ni los del visor.
- La tabla del visor no menciona búsqueda, copia ni atajos de prefijo del mux.
- No se puede editar, reordenar ni paginar la tabla: cabe entera y se recorta en
  terminales pequeñas.
- No se muestra estado del detector, recursos, perfil ni contenido de archivos.
- El modo copia y la búsqueda siguen siendo exclusivos del mux (`0051`, `0052`).

## Tests

- `crates/harpe-client/tests/viewer_help.rs`: 4 contratos — tabla acotada que
  nombra `F1`, `Ctrl+Shift+Q`, historial con `Mayús+RePág`/`Mayús+ReAv`, rueda,
  cierre y paso al hijo; alternancia de `F1` con cierre por cualquier tecla sin
  reenvío; el chord de salida gana sobre el overlay abierto; geometría y recorte
  por carácter en terminal diminuta.
- `crates/harpe-tui/tests/agents_help.rs`: 3 contratos — tabla acotada con
  `?`, `j`, `k`, `Enter`, clic, `q` y `Esc`; geometría dentro de una terminal
  60x12; y overlay dibujado sobre el dashboard sin cambiar la entrada por
  defecto.
- `crates/harpe-client/src/render.rs`: 1 contrato de render — el modal aparece
  y desaparece sin cambio de snapshot, permanece al llegar nueva salida del
  hijo y no deja restos al cerrar.

## Verificación (Windows, 2026-11-29)

- Tests primero: los contratos fallaron antes de la implementación con
  `unresolved import harpe_client::help`, `render_dashboard_with_help` ausente y
  `agents_help_lines` ausente; el contrato de render falló con
  `draw_if_changed_with_help` ausente.
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
  -D warnings`, `target/verify-all.ps1` (`OK targets: 93`, `Failed targets: 0`)
  y `cargo build --release`: en verde.
- Comprobación interactiva en un daemon privado, dos sesiones PowerShell vivas
  y un PTY de Orca:
  - `harpe agents` mostró `?` en la barra inferior. Al enviar `?` apareció
    `┌ Ayuda de agentes ┐` con `Controles`, `j / abajo`, `k / arriba`,
    `Enter / clic`, `?`, `q / Esc` y `cualquier tecla cierra esta ayuda`.
  - Enviar `q` con la ayuda abierta cerró el modal y dejó el dashboard en pie:
    la tecla no actuó como salida de la barra lateral.
  - `Enter` adjuntó la sesión al visor. Enviar `F1` como secuencia `ESC O P`
    abrió `┌ Ayuda del visor ┐` con las nueve líneas, incluidas
    `Ctrl+Shift+Q`, `Mayús+RePág`, `Mayús+ReAv` y `rueda`.
  - La primera `z` cerró el visor sin eco en el prompt del hijo; la segunda `z`
    sí mostró `PS C:\Users\mange> z`. Un segundo `F1` volvió a abrir y un
    tercero cerró: la alternancia funciona en los dos sentidos.
  - La CLI de Orca no sintetiza modificadores en `terminal send`, así que
    `Ctrl+Shift+Q` se cubre con el contrato `is_exit_key` y con el orden de
    ramas en el bucle, no con un envío sintético.
- Terminal cerrada y daemon privado apagado; sin pushes.

## Consecuencias

- Cada vista explica sus propias teclas en el mismo sitio donde se usan, con el
  prefijo y el alcance correctos.
- Compartir la geometría evita que el visor y la barra lateral divergan en
  límites o en recorte de caracteres.
- Al añadir una tecla a una vista, su tabla y su contrato son el único sitio que
  hay que actualizar.
