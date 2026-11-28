# 0037 — Flujo propio, slice 23: anotaciones en la barra lateral

Fecha: 2026-11-27
Estado: implementado; pendiente de revisión humana

## Contexto

`0034` convierte hallazgos de revisión en un handoff acotado para un panel, y
`0026` muestra el nivel de revisión en `harpe agents` y en el título del mux. Entre
ambos queda un hueco visible para quien supervisa varios paneles: saber *cuántos*
hallazgos declaró alguien, y de qué severidad, sin abrir el JSON ni convertir
notas en texto de panel. Este slice cierra ese hueco con una observación de sólo
lectura, reutilizando el mismo archivo que ya valida `harpe review annotate`.

## Decisión

1. **El archivo sigue siendo del revisor.** La observación lee
   `.harpe/review-findings.json`, el mismo JSON con `schema:
   harpe-review-findings/v1` que acepta `harpe review annotate`. Si no existe, el
   estado es `no_findings`; si está roto o contiene secretos, es `error` con un
   mensaje de una línea y tope de 160 caracteres. Nunca se crea ni se reescribe.
2. **Sólo cuentan los campos declarados.** Se cuentan los hallazgos totales y los
   de severidad `alto`, `medio` y `bajo` con los mismos tipos de `harpe-review`.
   Las notas, las lentes, las rutas de archivo y cualquier texto libre se
   descartan: no aparecen en la fila, en el detalle ni en el título del mux.
3. **El hash viene del candidato congelado, no del JSON.** Se acorta a ocho
   caracteres y se toma del mismo candidato que ya observa `revisión`. Un hash
   ausente o inválido se reporta como `sin candidato`; el archivo escrito a mano
   no puede inventar un hash ajeno.
4. **Dos superficies, misma verdad.** `harpe agents` añade `a:<n>` a la fila y
   `anotaciones: <n> hallazgos · <a> alto · <m> medio · <b> bajo · <hash>` al
   detalle. El mux añade `a:<n>` al título del panel. En `--plain` el marker no
   se dibuja, igual que el icono del detector y el paso.
5. **El perfil manda.** La observación comparte la pieza `review`: `minimo` y un
   panel `off` muestran `off` y no leen el archivo. El estado del PTY, el paso
   determinista y las notificaciones no cambian; las anotaciones nunca notifican.
6. **Caché corta y sin sorpresas.** La observación en vivo se recalcula como
   máximo cada cinco segundos, el mismo intervalo que la revisión. Un archivo
   roto deja la barra visible y se muestra como error acotado.
7. **`workflow state` expone el mismo estado.** Añade la clave `annotations` con
   `off`, `no_findings`, `ready` (con recuentos y hash corto) o `error`. Es de
   sólo lectura: no hay daemon, protocolo, hooks, configuración global ni
   llamada a modelo nuevos.

## Interfaz

```powershell
harpe agents --repo .          # fila a:<n> y detalle anotaciones: ...
harpe mux                      # título del panel con a:<n>
harpe mux --plain              # sin marker de anotaciones
harpe workflow state --repo .  # clave annotations, JSON acotado
```

Extracto del estado observado:

```json
{
  "annotations": {
    "kind": "ready",
    "findings": 4,
    "high": 1,
    "medium": 2,
    "low": 1,
    "candidate": "01234567"
  }
}
```

## Alcance explícito

- No se parafrasea ninguna nota: para el handoff sigue vigente
  `harpe review annotate` (`0034`), y para la línea de tiempo
  `harpe delegate trace` (`0036`).
- Un archivo con secretos se reporta como error sin reproducir el valor, igual
  que en el propio `harpe-review`.
- No se lanza ningún modelo ni se toma decisión: las anotaciones son datos para
  la persona que mira los paneles.

## Tests

- `crates/harpe-tui/tests/annotations.rs`: 8 tests (estado vacío, recuentos sin
  notas, hash ausente o inválido, error acotado sin secretos, caché y `off`, y
  tres contratos de `workflow state` con perfil, hash y filtrado).
- `crates/harpe-tui/tests/agents_dashboard.rs`: 2 tests de render en `TestBackend`
  (fila y detalle visibles; panel `off` oculta las anotaciones sin ocultar el
  estado del PTY).
- `crates/harpe-tui/tests/plain_mode.rs`: 1 test del marker en `--plain`.

## Verificación (Windows, 2026-11-27)

- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
  -D warnings`, `cargo test --workspace -j 1` y `cargo build --release`: en
  verde, con `CARGO_TARGET_DIR` aislado.
- `scripts/sidebar-annotations-check.ps1`: 26 checks de extremo a extremo en
  verde; como en scripts anteriores usa patrones ASCII por Windows PowerShell
  5.1.
- Regresión en verde: `review-sidebar-check.ps1` y `sidebar-step-check.ps1`.
- `git diff --check`: sin errores. No se hizo ninguna llamada a modelo ni se
  lanzó un panel.

## Consecuencias

- La persona ve de un vistazo cuántos hallazgos hay y si alguno es `alto`, sin
  salir del multiplexor ni abrir archivos ajenos.
- El siguiente paso es la revisión humana de este slice; no hace falta una nueva
  pieza de protocolo.
