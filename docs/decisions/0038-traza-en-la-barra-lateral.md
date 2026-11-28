# 0038 — Flujo propio, slice 24: traza en la barra lateral

Fecha: 2026-11-27
Estado: implementado; pendiente de revisión humana

## Contexto

`0036` reconstruye el audit local de delegaciones como una línea de tiempo
acotada y `0030` mide el valor con veredictos humanos. Quien supervise varios
paneles no ve hoy ese trabajo: la barra lateral muestra estado del agente,
paso, revisión y anotaciones, pero no cuántas delegaciones se lanzaron ni si
dieron resultado. Este slice añade esa lectura sin convertir el audit en un
nuevo canal de instrucciones.

## Decisión

1. **Se reutiliza el lector existente.** La observación llama a
   `harpe_delegate::trace` sobre `.harpe/delegations.jsonl`, el mismo archivo y
   el mismo saneamiento que `harpe delegate trace`. No se abre un segundo
   parser ni se interpreta texto libre del audit.
2. **Sólo cruzan números.** Se cuentan eventos visibles y las acciones
   declaradas (`aplicar`, `lanzar`, `resultado`, `cerrar`) y los veredictos
   humanos (`valió`, `no valió`, `incierto`). Los eventos más allá de 40 y las
   líneas ilegibles se cuentan como `ocultos` e `ilegibles`, nunca se copian.
3. **Nada sensible llega a la UI.** Notas, tokens, motivos, rutas de worktree y
   hashes no aparecen en la fila, el detalle ni el título. El marcador es sólo
   `d:<n>`. La línea de detalle se limita a 60 caracteres y los mensajes de
   error a 160, en una sola línea.
4. **Dos superficies, misma verdad.** `harpe agents` añade `d:<n>` a la fila y
   `delegación: <n> eventos · ...` al detalle; el mux añade `d:<n>` al título.
   En `--plain` el marcador desaparece, igual que el icono del detector, el
   paso y las anotaciones. El conteo cero se omite en el detalle para no
   desperdiciar ancho.
5. **El perfil manda.** La observación sigue la pieza `notices`: `minimo` y un
   panel `off` muestran `off` y no leen el audit. El estado del PTY, el paso
   determinista y las notificaciones no cambian; la traza nunca notifica.
6. **Caché corta.** La observación en vivo se recalcula como máximo cada cinco
   segundos, el mismo intervalo que la revisión y las anotaciones.
7. **`workflow state` expone el mismo estado.** Añade la clave `trace` con
   `off`, `no_events`, `ready` (sólo recuentos) o `error`. Es de sólo lectura:
   no hay daemon, protocolo, hooks, configuración global ni llamada a modelo
   nuevos.

## Interfaz

```powershell
harpe agents --repo .          # fila d:<n> y detalle delegación: ...
harpe mux                      # título del panel con d:<n>
harpe mux --plain              # sin marcador de delegaciones
harpe workflow state --repo .  # clave trace, JSON acotado
```

Extracto del estado observado:

```json
{
  "trace": {
    "kind": "ready",
    "events": 6,
    "apply": 1,
    "launch": 1,
    "outcome": 3,
    "remove": 1,
    "valio": 1,
    "no_valio": 1,
    "incierto": 1,
    "hidden": 0,
    "unreadable": 0
  }
}
```

## Alcance explícito

- No se parafrasea ninguna nota: para el handoff sigue vigente
  `harpe delegate trace` (`0036`) y para el valor `harpe delegate value`
  (`0030`).
- No se lanza ni se cierra ningún panel: `d:<n>` es dato para la persona, no
  una invitación a actuar.
- Un audit ilegible se muestra como error acotado sin ocultar el PTY.

## Tests

- `crates/harpe-tui/tests/delegation_sidebar.rs`: 7 tests (estado vacío,
  recuentos sin texto libre, ocultos e ilegibles, error acotado, caché y `off`,
  resumen sin campos de texto y tres contratos de `workflow state` con perfil).
- `crates/harpe-tui/tests/agents_dashboard.rs`: 2 tests de render en
  `TestBackend` (fila y detalle visibles; panel `off` oculta la traza sin
  ocultar el estado del PTY).
- `crates/harpe-tui/tests/plain_mode.rs`: 1 test del marcador en `--plain`.

## Verificación (Windows, 2026-11-27)

- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
  -D warnings`, `cargo test --workspace -j 1` y `cargo build --release`: en
  verde, con `CARGO_TARGET_DIR` aislado.
- `scripts/sidebar-trace-check.ps1`: 31 checks de extremo a extremo en verde;
  como en scripts anteriores usa patrones ASCII por Windows PowerShell 5.1.
- Regresión en verde: `sidebar-annotations-check.ps1`,
  `review-sidebar-check.ps1` y `sidebar-step-check.ps1`.
- `git diff --check`: sin errores. No se hizo ninguna llamada a modelo ni se
  lanzó un panel.

## Consecuencias

- La persona ve de un vistazo cuánto se delegó y si hubo veredictos, sin abrir
  el audit ni salir del multiplexor.
- El siguiente paso es la revisión humana de este slice; no hace falta una
  nueva pieza de protocolo.
