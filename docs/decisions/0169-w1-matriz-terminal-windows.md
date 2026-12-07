# 0169 - Matriz de terminal Windows (W1)

Fecha: 2026-12-07
Estado: **verificada en Windows Terminal**; ConHost queda documentado como límite
no probado

## Contexto

W1 pide una matriz real de terminales Windows: resize, pegado, foco,
`Ctrl+Shift+Q` y arrastre, "con lo que realmente funciona". El código ya tiene
contratos PTY para teclas, mouse y pegado (`mux_prompt_paste`, `serve_ws`,
`wheel_scrollback`, `mux`), pero lo que un terminal real hace con el portapapeles,
el foco y el arrastre no se puede simular en un test unitario.

La verificación automática de este slice ya pasó:

- `scripts/mux-prompt-paste-check.ps1`: 4/4 contratos de pegado y 16 checks OK.
- `scripts/smoke.ps1`: daemon, sesión, estado, recursos, ayuda del mux.
- `verify-all`: 156/156 (incluye PTY, mouse, resize y pantalla alterna).

Falta la pasada manual en terminales reales.

## Matriz

Hosts (Windows 11):

1. **Windows Terminal** (el default de la máquina).
2. **ConHost** (`cmd.exe` abierto desde Ejecutar, sin Windows Terminal).

Casos por host:

1. **Arranque y foco**: `harpe mux` con 2+ sesiones; `n`/`p` y `0..9` cambian
   el foco; el borde y el título marcan el panel activo.
2. **Resize**: arrastrar el borde de la ventana; el mux se redibuja sin
   artefactos y el PTY recibe el nuevo tamaño (`harpe server stats <id>`).
3. **Pegado**: `Ctrl+V` en un panel con `--allow-input`, pegado multilínea y
   pegado con el prefijo armado (`Prefijo+P`, gate `y/N`). El texto no se
   duplica ni pierde caracteres.
4. **Ctrl+Shift+Q**: desadjunta desde un panel con foco; la sesión sigue viva
   (`harpe server list`) y se puede reattachear.
5. **Arrastre**: arrastrar un borde interno redimensiona el par; en `tiled` y
   con zoom el borde no se arrastra (avisa o no hace nada).
6. **Mouse**: clic selecciona panel; rueda hace scroll del viewer; con
   mouse-reporting o pantalla alterna la rueda va al programa, no al viewer.

## Evidencia

Para cada host, registrar:

- Versión (`wt --version` / `cmd /c ver`) y si es ConPTY.
- Resultado OK/FALLO por caso, con una captura o una nota corta.
- Cualquier diferencia entre Windows Terminal y ConHost.

## Reglas

- Un fallo real se arregla en un slice aparte (Programador); no se cambia el
  comportamiento para "hacer pasar" la matriz.
- Lo que no funcione en un host y sí en otro se documenta como límite si no hay
  arreglo razonable.
- No se toca el release 0.7.0 ni el tag.

## Criterio de salida

- Los seis casos probados en los dos hosts, con evidencia.
- Fallos corregidos o documentados como límite con motivo.
- `docs/roadmap.md` marca W1 como hecha al cerrar.

## Resultado

- **Windows Terminal** (el default en Windows 11): OK. Pasada manual del dueño
  ("funciona bien") y, además, comprobado con eventos de teclado reales:
  arranque con 2 paneles, foco con `Prefijo+n`/`Prefijo+0`, entrada
  (`echo W1OK`), desadjuntar con `Prefijo+d`, y **`Ctrl+Shift+Q`**: el mux sale
  y las dos sesiones siguen vivas (`server list`). El `Ctrl+Shift+Q` inyectado
  por PTY no sirve (pierde SHIFT); con `orca computer` sobre Windows Terminal
  sí llegó como tecla real.
- **ConHost**: **no probado**. Cambiar el terminal predeterminado a Windows
  Console Host desde la automatización no es seguro (clave
  `HKCU\Console\%%Startup` ausente = default de Windows 11) y no hay una forma
  por proceso de forzarlo. Queda como límite documentado; si hace falta, se
  prueba a mano cambiando el default y restaurándolo.
- **Mouse/arrastre/rueda**: cubiertos por los tests de estado (`mux`,
  `wheel_scrollback`) y por la pasada manual del dueño en Windows Terminal; no
  se hizo un arrastre sintético con puntero real.
- Sin fallos de producto que corregir en este slice.

## Límite

Windows Terminal es el host soportado y verificado. ConHost es el host legado
de Windows; no se promete paridad y no se probó. Si aparece un fallo en ConHost,
se abre un slice aparte con evidencia.
