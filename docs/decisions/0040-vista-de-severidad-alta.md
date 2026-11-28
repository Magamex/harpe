# 0040 — Flujo propio, slice 26: vista de severidad alta en el mux

Fecha: 2026-11-28
Estado: implementado; pendiente de revisión humana

## Contexto

`0037` publica `a:<n>` en cada título del mux contando todos los hallazgos. En
una supervisión con muchas señales, ese número mezcla severidades distintas: un
hallazgo `bajo` tiene el mismo peso visual que uno `alto`. Este slice añade una
vista enfocada sin tocar el archivo, la observación compartida ni la barra
lateral.

## Decisión

1. **Una opción explícita del mux.** `harpe mux --severity all|high`, con
   `all` como valor por defecto, conserva el comportamiento anterior. `high`
   cuenta sólo los hallazgos `alto` y `medio` en el marker `a:<n>`.
2. **Sólo el título cambia.** La vista pasa por el ya existente
   `AnnotationStatus`; no hay un segundo lector de `review-findings.json`. El
   detalle de `harpe agents`, `harpe workflow state` y `harpe workflow prompt`
   siguen exponiendo `findings`, `high`, `medium` y `low`.
3. **Sin texto libre nuevo.** El marker sigue siendo ` a:<n>`: un espacio, la
   etiqueta y un número. No se copian notas, lentes, rutas ni el candidato.
   Un estado `off`, `no_findings` o `error` sigue sin producir marker; un error
   nunca se muestra en el borde.
4. **Misma disciplina de visualización.** `--plain` oculta el marker también en
   `high`, y el perfil por panel (`minimo`, `off`, overrides) decide igual que
   antes si ese panel lee anotaciones. La vista no modifica el perfil ni lo
   guarda.
5. **Sin efectos.** No se escribe, no se crea ni cierra panel, no se lanza
   modelo, no se ejecuta ningún paso y no hay daemon, protocolo, hooks ni
   configuración global nuevos.

## Interfaz

```powershell
harpe mux                         # por defecto: all, cuenta todos los hallazgos
harpe mux --severity high         # a:<n> cuenta alto + medio
harpe mux --severity high --plain # el marker sigue oculto
```

Con tres hallazgos (`1 alto`, `1 medio`, `1 bajo`), el título pasa de `a:3` a
`a:2`; el detalle de `harpe agents` sigue mostrando los tres niveles.

## Alcance explícito

- No es un filtro de archivos: no se descarta ni se reescribe ningún hallazgo.
- No cambia el nivel del review ni el paso determinista.
- No sustituye a `harpe review annotate` (`0034`), que sí lleva las notas al
  handoff cuando una persona lo pide.
- No añade atajos de teclado: la vista se elige al arrancar el mux.

## Tests

- `crates/harpe-tui/tests/annotations_severity.rs`: 5 tests de contrato
  (recuento `alto + medio`, ausencia de texto libre, estados silenciosos,
  `--plain` y ayuda CLI).
- `crates/harpe-tui/src/annotations.rs`: 1 test de unidad para el recuento por
  severidad.
- Regresión: `plain_mode.rs` y `annotations.rs` siguen sin cambios de
  comportamiento.

## Verificación (Windows, 2026-11-28)

- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
  -D warnings`, `cargo test --workspace -j 1` y `cargo build --release`: en
  verde, con `CARGO_TARGET_DIR` aislado.
- `scripts/annotations-severity-check.ps1`: 18 checks de extremo a extremo en
  verde; comprueba la ayuda y el rechazo de valores desconocidos sin llegar a
  abrir el mux, que `workflow state` conserva los tres niveles y que no se
  escriben archivos.
- Regresión en verde: `sidebar-annotations-check.ps1`,
  `workflow-prompt-check.ps1`, `plain_mode`, `annotations` y
  `workflow_handoff`.
- `git diff --check`: sin errores. No se lanzó un panel ni se llamó a un modelo.

## Consecuencias

- La persona puede concentrar el título en lo que requiere atención sin perder
  la evidencia completa en la barra lateral ni en los informes.
- El siguiente paso es la revisión humana de este slice; no hace falta una
  nueva pieza de protocolo.
