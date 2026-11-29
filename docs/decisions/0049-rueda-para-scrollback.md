# 0049 — Rueda para scrollback

Fecha: 2026-11-29
Estado: implementado y verificado; pendiente de aprobación para commit

## Contexto

El mux y el visor adjunto ya permitían `Shift+PageUp`/`Shift+PageDown` para
caminar el historial, pero la rueda del mouse no hacía nada en Harpe: los
notches se ignoraban o se enviaban al PTY sin ninguna decisión. El documento base
pide navegar el scrollback del multiplexor; `0010` dejó el viewport detrás del
cursor y `0048` conservó los marcadores de scroll en el layout. Este slice
cubre la rueda vertical en el panel enfocado y en el visor adjunto, sin tocar
el daemon ni el protocolo.

## Decisión

1. **Propiedad antes de codificar.** `harpe-client::input::wheel_action`
   decide quién se queda el notch, usando los `Modes` del snapshot:
   - si el hijo pidió mouse reporting (`1000`/`1002`/`1003`), la rueda se
     reenvía al PTY con `mouse_to_bytes` y Harpe no mueve su viewport;
   - si no hay reporting y la pantalla es alternativa, el notch se ignora:
     no hay historial que caminar;
   - en cualquier otra pantalla, Harpe desplaza su propio scrollback.
   Clics, arrastres y ruedas horizontales conservan su ruta anterior.
2. **Tres líneas por notch.** `WHEEL_LINES = 3`. `scroll_up_lines` y
   `scroll_down_lines` usan el mismo `Grid` de alacritty_terminal que ya
   usaban `Shift+PageUp`/`Shift+PageDown`, con clamping en ambos extremos. El
   snapshot resultante lleva `display_offset`, oculta el cursor cuando el
   viewport no está en el fondo y muestra la ventana de líneas antigua.
3. **Volver al cursor al teclear.** Escribir cualquier tecla que no sea
   ignorada vuelve al fondo antes de enviar el byte al PTY. No se amplió al
   pegado: éste mantiene su contrato de `0041`. El ratón no cambia esa regla.
4. **La rueda local no pide confirmación.** En el mux, la decisión de
   propiedad se toma antes de `gate_input`, igual que `Shift+PageUp`: un panel
   ajeno sin token no se habilita sólo por mirar su historial. Sólo los
   notches reenviados al hijo pasan por la verificación del panel delegado.
5. **Marcador visible.** El título del mux termina con `↕N`, donde `N` es
   `display_offset`. Aparece también con `--plain`, porque es geometría de la
   vista y no estado del agente; desaparece al volver al fondo.
6. **Sin pieza nueva.** No hay daemon, protocolo, hooks, configuración global,
   escritura ni llamada a modelo. El perfil por panel y los contadores de
   `harpe profile cost` no cambian.

## Interfaz

```text
rueda arriba / abajo       # panel enfocado o visor adjunto
ScrollUp                   # -3 líneas hacia el historial, si Harpe la posee
ScrollDown                 # +3 líneas hacia el cursor, con clamping
cualquier tecla            # vuelve al fondo y luego envía la tecla al PTY
↕N                         # marcador del título del mux; N = display_offset
```

En OpenCode, que reporta mouse, la rueda sigue siendo del agente; en una
pantalla alternativa sin reporting, no se desplaza nada.

## Alcance explícito

- No cambia el resize del PTY: el viewport es del cliente, la geometría del
  hijo sigue dependiendo de `alive` como en `0014`.
- No guarda el offset en el layout persistido de `0048`: al reconectar se
  vuelve al fondo.
- No rueda horizontal, no inició sesiones y no escribe archivos.
- El daemon sigue sin exponer tokens ni modos nuevos en `session.list`.

## Tests

- `crates/harpe-client/tests/wheel.rs`: 4 contratos puros de propiedad
  (sin reporting, con reporting, pantalla alternativa y eventos no verticales)
  y el valor de `WHEEL_LINES`.
- `crates/harpe-emulator/tests/emulator.rs`: historial visible, cursor oculto,
  clamping y vuelta al fondo con `scroll_down_lines`.
- `crates/harpe-tui/tests/wheel_scrollback.rs`: 4 contratos del visor local y
  del título: rueda y tecla, rueda abajo, mouse reporting y pantalla
  alternativa, y marcador `↕N` también en `--plain`.
- `crates/harpe-tui/tests/plain_mode.rs`: llamadas actualizadas a
  `pane_title`; regresión del resto del workspace.

## Verificación (Windows, 2026-11-29)

- Tests primero: los contratos nuevos se escribieron antes de cablear la
  rueda en `view.rs`, `session.rs` y `mux_run.rs`.
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
  -D warnings`, `cargo test` por target (`OK targets: 85`, `Failed targets: 0`)
  y `cargo build --release`: en verde. El verificador por target reintenta los
  `LNK1104` transitorios del linker de Windows; no hubo fallos de test.
- Comprobación interactiva en una pipe privada con un daemon real, tres PTYs
  vivos y el mux en un PTY de Orca:
  - Un hijo con salida continua sin mouse reporting mostró `↕53` en su título
    y líneas antiguas en el panel tras varios notches de rueda arriba.
  - Una ráfaga larga de rueda abajo llevó el offset a cero y eliminó el
    marcador; una tecla posterior también devolvió el viewport al cursor
    después de volver a scrollear.
  - Los eventos se inyectaron como secuencias SGR 1006 reales en el PTY del
    mux (`ESC[<64;...M` y `ESC[<65;...M`), que crossterm interpretó como
    `ScrollUp`/`ScrollDown`; el renderer de Orca no entregó la rueda física del
    mouse al PTY, así que no se cuenta esa ruta como verificada.
  - La rama de pantalla alternativa y la de mouse reporting quedan cubiertas
    por los contratos automáticos: el hijo de prueba no llegó a activar
    `?1049`, por lo que no se reclama comprobación visual de esa rama.
- El daemon privado se apagó al terminar; no quedaron procesos `harpe` ni
  artefactos fuera de `target/`. Sin push y sin configuración global.

## Consecuencias

- La persona puede leer un prompt largo o un error reciente en cualquier panel
  sin perder el foco ni abrir un modal.
- Un agente que dibuja su propio scroll con mouse reporting conserva la rueda;
  Harpe no compite con él.
- El marcador `↕N` hace visible que la vista está desplazada, incluso en modo
  tmux puro. La sonda automática no sustituye a la revisión en PTY real.
