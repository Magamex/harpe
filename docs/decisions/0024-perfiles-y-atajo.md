# 0024 — Perfiles de flujo y atajo de derivación

Fecha: 2026-11-27
Estado: implementado; verificación automática en verde, pendiente de revisión
humana

## Contexto

El benchmark local de `0023` mostró que el flujo propio cuesta más tiempo y
pasos en tareas chicas, y que su contribución más clara es preventiva: los
guardarraíles rechazaron la escritura insegura donde el brazo manual la hizo.
Hasta este slice las piezas del flujo estaban siempre activas: no había forma
de elegir ese costo por proyecto ni de derivar una sola sesión sin desactivar
el flujo para todo el repositorio.

La respuesta tiene que ser consciente y visible, no un interruptor global
oculto. Tampoco puede convertir la evidencia local en una estimación de tokens
o de tiempo de modelo: aquí sólo se puede contar lo que los archivos ya
escribieron.

## Decisión

1. **Nueva crate `harpe-profile`**, sin dependencias del daemon. Define un
   archivo de proyecto editable a mano, `.harpe/profile.json`:

   ```json
   {
     "schema": "harpe-profile/v1",
     "project": "equilibrado",
     "panels": { "abc123": "off" }
   }
   ```

   Un archivo ausente equivale a `equilibrado` sin overrides. Un archivo
   presente con otro esquema o un perfil desconocido es un error, no un valor
   por defecto silencioso.

2. **Tres perfiles declarados.** Todos mantienen el guardarraíl activo:

   | Perfil        | Memoria al arrancar | Tareas | Recibos | Noticias por archivo | Guardarraíl |
   |---------------|---------------------|--------|---------|----------------------|-------------|
   | `minimo`      | 0 entradas, 0 chars | no     | no      | no                   | sí          |
   | `equilibrado` | 5 entradas, 1200 chars | sí  | sí      | sí                   | sí          |
   | `riguroso`    | 10 entradas, 2000 chars | sí | sí      | sí                   | sí          |

   `off` no es un cuarto perfil: es un modo por panel que apaga todas las
   piezas anteriores y deja el guardarraíl. Un panel también puede fijar uno de
   los tres perfiles con `inherit` para volver al proyecto.

3. **CLI de solo lectura y escritura acotada:**

   ```powershell
   harpe profile show                       # plan efectivo y costo, en JSON
   harpe profile show --panel abc123        # plan de un panel
   harpe profile cost                       # sólo contadores, en JSON
   harpe profile set minimo --repo .        # perfil del proyecto
   harpe profile panel abc123 off --repo .  # derivación de un panel
   harpe profile panel abc123 inherit --repo .
   ```

   `set` y `panel` pasan por `harpe-guard`: respetan el límite del repositorio,
   rechazan rutas sensibles y dejan un `.harpe-backup` antes de reemplazar el
   archivo. No escriben `AGENTS.md`, hooks ni configuración global.

4. **Efecto real, no sólo decorativo:**
   - `harpe server new --profile-dir .harpe` toma los límites de memoria del
     perfil. `--memory-limit` y `--memory-max-chars` siguen ganando cuando el
     perfil permite inyección; un plan sin memoria (o derivado) devuelve cero y
     no inyecta nada aunque se pasen esas banderas. Sin `--profile-dir` se
     mantienen los valores anteriores de `0016`.
   - `harpe agents` muestra `perfil`, `panel` y `costo` en la barra lateral y
     filtra la evidencia derivada de archivos según el plan de cada panel. El
     estado del PTY y sus notificaciones no se filtran: un permiso pendiente
     sigue avisando aunque el panel esté en `off`.
   - `harpe workflow state --panel <id>` es de solo lectura e imprime el perfil
     efectivo junto al estado derivado, para poder comprobar el filtro sin TUI.
   - `harpe mux --profile-dir .harpe` añade `f:<perfil> <bytes>` a cada título;
     un panel derivado muestra `f:off`. `Prefijo+f` alterna el panel enfocado
     entre su modo normal y `off`, recuerda ese modo durante la sesión y lo
     restaura al volver. El guardarraíl sigue activo en ambos sentidos; si la
     escritura falla, se revierte el cambio en memoria y se avisa en la barra.

5. **Contadores derivados de archivos.** `CostReport` cuenta `.md` en
   `memory/` y `tasks/`, y `.json` en `receipts/`. Publica archivos y bytes,
   también desglosados por pieza, y `enabled_bytes` sólo suma las piezas que el
   plan efectivo lee. No mide tiempo, no cuenta tokens y no inventa ahorros.

6. **Sin cambios en el daemon, el protocolo, los hooks ni la configuración
   global.** Los perfiles se leen en el cliente y en el comando de creación de
   sesiones; el pipe y `session.list` quedan intactos.

## Alternativas descartadas

- Mantener todas las piezas siempre activas: ignora la evidencia de `0023`.
- Apagar el guardarraíl en `minimo` o `off`: es seguridad, no costo de contexto.
- Poner los perfiles en el daemon: habría cambiado el protocolo y obligado a
  reiniciar sesiones vivas para cambiar de modo.
- Estimar tokens o duración en `profile cost`: no hay medición local que lo
  sostenga y mezclaría evidencia con conjetura.

## Verificación

- `cargo test --workspace -j 1`: en verde; contratos de perfiles, presupuesto
  de memoria, filtro de evidencia, banner del dashboard, título del mux y
  toggle con restauración del perfil explícito.
- `cargo fmt --all -- --check` y
  `cargo clippy --workspace --all-targets -- -D warnings`: en verde.
- `.\scripts\profile-check.ps1`: `PROFILE CHECK OK`; comprueba esquema,
  perfiles, backups, overrides, contadores, filtro de `workflow state --panel`
  y el rechazo de escrituras fuera del repo. Todo queda bajo `target/`.
- `.\scripts\check.ps1`, los checks de las piezas anteriores, `bench/check.ps1`
  y `bench/run.ps1 -Rounds 7`: en verde.
- No hubo verificación interactiva con OpenCode ni llamadas a modelo. El
  atajo `Prefijo+f` se cubre con tests de decisión; sigue pendiente de revisión
  humana antes de commitear.

## Consecuencias

- El flujo queda explícitamente opcional y proporcional: `minimo` para tareas
  chicas, `equilibrado` por defecto y `riguroso` cuando haga falta más contexto.
- La derivación es local y reversible, y el costo efectivo por panel es visible
  en el título del multiplexor.
- La siguiente pieza candidata sigue siendo revisión por niveles y delegación
  de la sección 5.5 del documento base, aún postergada.
