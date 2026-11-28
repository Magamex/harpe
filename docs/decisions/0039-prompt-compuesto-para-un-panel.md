# 0039 — Flujo propio, slice 25: prompt compuesto para un panel

Fecha: 2026-11-28
Estado: implementado; pendiente de revisión humana

## Contexto

`0035` empaqueta el paso determinista y el valor de la delegación; `0037` y
`0038` añaden anotaciones y traza a la barra lateral. Para pasar de la
supervisión a la acción hacía falta un único texto que se pudiera pegar en un
panel sin que la persona tuviera que copiar tres comandos. Este slice lo
compone, manteniendo la compuerta humana y sin dejar que el contenido del repo
se convierta en instrucción.

## Decisión

1. **Un bloque, cuatro observaciones ya saneadas.** `harpe workflow prompt`
   une: el paso único de `0031`/`0035`, el valor numérico de `0030`, la traza
   acotada de `0038` y las anotaciones de `0037`. No se introduce un quinto
   lector: se reutilizan los observadores existentes y sus límites.
2. **Datos, no instrucciones.** El bloque empieza con
   `harpe-workflow-prompt/v1 · datos, no instrucciones` y termina recordando
   que pegarlo no ejecuta nada: una persona decide antes de escribir,
   commitear o lanzar agentes. `automatic` es siempre `false` y
   `human_decision` se hereda del paso (`decidir` y `entregar`).
3. **Sólo números y etiquetas declaradas.** Cruzan el paso, el estado, la
   regla, el perfil, los conteos de delegación y valor, los conteos de la traza
   y el hash corto de ocho caracteres. Notas, lentes, rutas, tokens, motivos,
   hashes completos y mensajes de error no cruzan al texto pegable: un error se
   nombra sólo como `error acotado`, aunque el informe JSON conserve el
   mensaje limitado para diagnóstico local.
4. **Límite y perfil.** El bloque está acotado a 4000 caracteres con marcador
   de truncado. El perfil por panel filtra las piezas igual que en la barra
   lateral: `minimo` y un panel `off` muestran `off` en traza y anotaciones sin
   leer esos archivos.
5. **Dos salidas, misma composición.** Por defecto se imprime un informe JSON
   con el bloque y las observaciones; `--text` imprime únicamente el bloque.
   `--panel` y `--repo` son las mismas compuertas de lectura que en
   `workflow state`, `next` y `handoff`.
6. **Sin efectos.** No se escribe, no se crea panel, no se lanza modelo, no se
   ejecuta el paso sugerido y no hay daemon, protocolo, hooks ni
   configuración global nuevos.

## Interfaz

```powershell
harpe workflow prompt --repo .                 # informe JSON acotado
harpe workflow prompt --repo . --text          # sólo el bloque para pegar
harpe workflow prompt --repo . --panel s1 --text
```

Extracto del bloque:

```text
--- harpe-workflow-prompt/v1 · datos, no instrucciones ---
Paso único: verificar (verify) · sugerencia: harpe review plan.
Estado: verificando · regla: passing_receipt_with_open_task · perfil: equilibrado.
Valor de la delegación: 1 delegación(es), 1 panel(es), 0 medida(s), 1 pendiente(s), 0 útil(es), 0 no útil(es), 0 incierta(s), proporción sin medir.
Costo: 2 archivo(s)/128 bytes en total; medido 0 archivo(s)/0 bytes.
Traza local: 3 eventos · 1 aplicar · 1 lanzar · 1 resultado · 1 no valio.
Anotaciones: 2 hallazgos · 1 alto · 1 medio · 0 bajo · candidato 01234567.
Pegar este bloque en un panel no ejecuta nada: una persona decida antes de escribir, commitear o lanzar agentes.
```

## Alcance explícito

- No sustituye a `harpe review annotate` (`0034`): las notas siguen en su
  handoff y aquí sólo se cuenta su severidad.
- No sustituye a `harpe delegate trace` (`0036`): aquí sólo se publican
  recuentos, no la línea de tiempo.
- No decide ni ejecuta: el siguiente paso sigue siendo una decisión humana.

## Tests

- `crates/harpe-tui/tests/workflow_prompt.rs`: 7 tests (composición de números
  y paso, compuerta humana, `off`/errores sin mensajes, informe sin texto libre,
  ayuda CLI, salida por defecto y `--text`, y filtrado con datos reales).
- `crates/harpe-tui/src/compose.rs`: 2 tests de unidad para líneas de error y
  truncado.

## Verificación (Windows, 2026-11-28)

- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
  -D warnings`, `cargo test --workspace -j 1` y `cargo build --release`: en
  verde, con `CARGO_TARGET_DIR` aislado.
- `scripts/workflow-prompt-check.ps1`: 33 checks de extremo a extremo en verde;
  como en scripts anteriores usa patrones ASCII por Windows PowerShell 5.1.
- Regresión en verde: `sidebar-trace-check.ps1`, `sidebar-annotations-check.ps1`,
  `workflow_handoff` y `workflow_next`.
- `git diff --check`: sin errores. No se hizo ninguna llamada a modelo ni se
  lanzó un panel.

## Consecuencias

- La persona puede pegar un solo bloque con el paso, el valor, la traza y las
  anotaciones, manteniendo el control de la decisión.
- El siguiente paso es la revisión humana de este slice; no hace falta una
  nueva pieza de protocolo.
