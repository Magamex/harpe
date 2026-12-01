# 0083 — Recursos coloreados por umbral

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `877d8b2`

## Contexto

`0081` llevó el resumen de memoria y CPU a las filas del picker, pero el dato
era texto plano: una sesión de 20 MiB y otra de 900 MiB se leían igual. El
título del panel, el detalle de `harpe agents` y el picker ya compartían
`format_resources`/`resource_summary`; faltaba una lectura rápida de urgencia
sin cambiar los números ni añadir muestreo.

## Decisión

1. **Dos bandas además de lo normal.** `ResourceLevel` es `Normal`, `Warn` o
   `High`. `resource_level` toma el peor resultado entre memoria y CPU sumada:
   - memoria: `512 MiB` pasa a `Warn` y `1 GiB` a `High`;
   - CPU: `50%` pasa a `Warn` y `90%` a `High`.
   Los hijos no suben la banda: son contexto del árbol, no consumo. Un CPU no
   finito se lee como cero, igual que en el formateador.
2. **Sólo el segmento de recursos se colorea.** `Warn` usa amarillo y `High`
   rojo; `Normal` deja el color por defecto. Se colorea el texto de memoria, CPU
   e hijos, nunca el id, la evidencia ni el comando. `resource_color` /
   `resource_style` centralizan la paleta.
3. **Un mismo criterio en las tres vistas.** El título de cada panel usa
   `pane_title_line`, cada fila del picker usa `picker_row_line` y el detalle de
   `harpe agents` aplica el mismo estilo a su línea `resources:`. El texto
   resultante es idéntico al de antes de colorear.
4. **`--plain` conserva el color.** El modo tmux puro oculta estados del
   detector, no la lectura de recursos; los números ya se mostraban y el color
   no añade información del agente. El resto de `--plain` no cambia.

## Alcance explícito

- Los umbrales son constantes de vista; no hay archivo de configuración ni
  banderas para cambiarlos en este slice.
- No se ordena ni se filtra por consumo: el orden sigue siendo el de `0067` y
  los prefijos del filtro no cambian.
- No hay muestreo nuevo, proceso, archivo, protocolo, daemon, hook ni
  configuración global. Se usa la última muestra de `session.list`.
- La copia `y`/`c` y el JSON de la CLI no llevan color ni nivel; el color es
  sólo presentación.

## Tests

- `resource_levels.rs` nace con 5 contratos: bordes de memoria (512 MiB / 1 GiB),
  bordes de CPU (50% / 90%, incluido más de 100%), peor métrica gana, hijos no
  colorean y CPU no finita se lee como cero; además, `Normal` no tiene color,
  `Warn` es amarillo y `High` es rojo.
- `picker_filter.rs` pasa de 34 a 35: `body_parts` separa el segmento de
  recursos sin alterar `body_line`, y una fila sin uso no inventa segmento.
- `mux_run` añade dos contratos de span: el título del panel y la fila del
  picker colorean sólo el segmento de recursos, con el texto exacto.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all.ps1` en verde (`OK targets: 105`,
  `Failed targets: 0`).

## Verificación (Windows, 2026-11-30)

- PTY real con un daemon privado y cuatro sesiones: base `cmd.exe` con
  `12.9 MiB · 0.0%`, memoria alta `773.6 MiB`, CPU alta `98.4%` y una memoria
  baja de control. El picker mostró los tres tramos en la misma lista, con los
  valores exactos y sin cambiar el orden ni el comando.
- El lector de pantalla de la terminal no conserva secuencias SGR, así que el
  color se comprobó en los contratos de span (`Color::Yellow` y `Color::Red`)
  además de la lectura de los valores en el PTY.
- `Prefijo+d` desadjuntó. El daemon privado, la terminal y el directorio
  aislado bajo `target/` quedaron cerrados y borrados.

## Consecuencias

- `0083` corrige la parte de `0081` que decía que no se coloreaba por consumo;
  el resto de `0081` sigue vigente.
- Cualquier vista nueva que muestre recursos debe usar `resource_level` para no
  inventar umbrales distintos.
- Si los umbrales resultan ruidosos en uso real, el siguiente paso es
  declararlos en el perfil; no se cambia el valor por defecto sin una decisión
  nueva y verificada.
