# 0187 — Leer el diff real de la sesión en la home

Fecha: 2026-12-09
Estado: propuesta (diseño; sin implementar)

Nota de numeración: `0186` quedó tomada por la decisión de atajos de teclado (commit `dd0b61c`), así que esta pieza es la **0187**. El pedido de elegir la próxima pieza se responde aquí.

## Contexto

El cockpit ya muestra árbol, sesiones con proyecto y nombre, terminales, bandeja, RDD, tareas y estado git. Para **revisar** un cambio, en cambio, la home sólo muestra un resumen: `diff: N archivos · +A · −R` (`serve/diff.rs`, `Summary`), sin rama ni parche. Ver *qué* cambió obliga a abrir el mux (`Prefijo+G`) o a escribir `git diff` en una terminal. La cuña del producto es la verificación y la evidencia; el paso que falta en la web es justamente leer el cambio que se va a congelar o acusar.

Medido antes de decidir, en esta máquina (Windows, índice tibio):

- `git status --porcelain=v1 -uall`: **52–71 ms** en un repo temporal con 3 archivos sucios; **94–140 ms** en este repo (0185).
- `git diff HEAD`: **55–71 ms** con 1.215 líneas; **63 ms** para un commit de 129 líneas; **76–127 ms** para rangos de 1.000–1.400 líneas.
- Parches reales de features: 0.21 → 7 archivos, 993 líneas, 33,4 KB; 0.20 → 35 archivos, 1.319 líneas, 48,2 KB; rango 0.20→0.21 → 14 archivos, 1.406 líneas, 47,8 KB.
- Costo total de un `collect` completo (status + diff + parseo + previews de no seguidos): **~110–250 ms**, dominado por el arranque de los procesos.
- El JSON pesa ~2× el parche: una feature típica ronda **100 KB**.

La medición cambia la forma: **no va en el poll de 5 s**. Sumar 100–250 ms por sesión al estado (que ya corre status y numstat, con presupuesto de 700/900 ms) lo marcaría `partial` y castigaría diff, routing y tareas. Va **bajo demanda**, con caché corta y topes; así el caso típico entra entero y el costo se paga sólo cuando alguien quiere leer.

Por qué esta pieza y no otra:

- **Firma**: depende de un certificado y de una decisión de operación, no de código; no se puede verificar en esta máquina.
- **Auto-update**: sin firma, descargar y reemplazar el binario es un riesgo de cadena de suministro; el roadmap lo pone en 1.0 junto con la firma, no antes.
- **Soak y auditoría**: son puertas de release (una corrida larga y una revisión externa), no slices que mejoren el cockpit.
- **Búsqueda entre paneles, cola/difusión, anotaciones**: la búsqueda no tiene RPC en el daemon (habría que inventarlo o adjuntar todos los tabs); la cola y la difusión escriben en sesiones y chocan con el gating de entrada; las anotaciones son una superficie de edición. Son piezas más grandes o de más riesgo.
- **Restaurar sesiones tras reiniciar el daemon**: grande y cerca de remoto; no es lo que más se usa hoy.

El diff es el único hueco que cierra el circuito de revisión reusando código ya probado (`diff::collect`), sin daemon, protocolo ni escritura.

## Decisión

### 1. `GET /api/diff?session=<id>` (sólo lectura, bajo demanda)

Respuesta nueva `harpe-diff/v1`, autenticada por el guard existente (cookie o `Bearer`):

```json
{
  "schema": "harpe-diff/v1",
  "session": "3f9a1c02-...",
  "project": "a1b2c3d4e5f6",
  "available": true,
  "reason": null,
  "files": [
    { "path": "src/x.rs", "status": "modified", "added": 3, "removed": 1,
      "lines": [ { "kind": "add", "text": "…", "line": 42 } ] }
  ],
  "notes": ["recortado: 120 líneas"],
  "truncated": false,
  "generated_at": 1765230000
}
```

- **Se reusa `crate::diff::collect(dir)`** (el del mux): status porcelain v1, `git diff HEAD`, previews de no seguidos (25 archivos, 120 líneas), filtro de rutas operativas y tope de 6.000 líneas/512 KB. No se escribe un segundo parser.
- Se **endurece** con `--no-optional-locks` y `GIT_OPTIONAL_LOCKS=0`, como ya hace `serve/diff.rs`: hoy el `collect` del mux puede refrescar el índice sin que el usuario lo pida. Es un cambio de una línea con el mismo resultado, sólo lectura real.
- `status` se publica en minúsculas (`modified|added|deleted|renamed|binary`); `line` es la línea real del archivo (0137) y `null` en meta/hunk.
- **Topes para la web**: 200 archivos, 2.500 filas, 192 KB de texto de filas, 400 caracteres por fila y 300 por ruta. Lo que no entra se corta por archivo dejando una fila `. recortado`, y `truncated` lo dice; el resto se ve en el mux o en la terminal. El caso típico (1.400 líneas, ~100 KB) entra completo.
- `available:false` + `reason` fijo (`sin directorio`, `no es un repositorio git`, `git no disponible`) devuelve 200; sólo un `session` desconocido es 404. Sin POST (405).

### 2. De sesión a directorio: sólo el servidor decide

El request **nunca** trae una ruta, sólo un id. El servidor refresca `session.list` y resuelve, en este orden:

1. `worktree` (delegado),
2. `repo` (delegado),
3. `cwd` (sesiones humanas desde 0184),
4. el root del proyecto que la atribución de 0182/0184 ya conoce (sesiones creadas desde la página con un daemon viejo),

y si no hay ninguno, `sin directorio`. Una sesión de la CLI contra un daemon viejo queda `sin directorio` en vez de adivinar el repo del servidor.

### 3. Caché propia, sin tocar el poll

`patch::Cache { at, report }` por directorio canónico, `REFRESH = 5 s`, `CACHE_ENTRIES = 8`, en `App` con **mutex propio**: si compartiera el lock de `Caches`, un `/api/diff` lento bloquearía `/api/state`. Se cachea el **reporte ya recortado** (máx. ~192 KB por entrada), no el `DiffView` crudo, para acotar memoria. El resumen de `/api/state` no cambia.

### 4. UI: leer sin salir de la home

- El bloque `diff` de la columna derecha se parte en `#diff-summary` (lo que hoy pinta el poll) y `#diff-view` (el visor). El poll sigue actualizando sólo el resumen: así no borra el visor abierto cada 5 s (el `renderDiff` actual limpia todo el bloque).
- Con sesión activa y cambios, el resumen suma `ver diff`. Al pulsarlo se pide una vez y se pinta: lista de archivos (`ruta · estado · +A −R`) y, para el archivo elegido, las filas con su número de línea y color por tipo (add/del/contexto/hunk/meta). Un clic cambia de archivo sin otra request; `refrescar` vuelve a pedir, `cerrar` vuelve al resumen.
- Si no hay sesión activa: `abrí una sesión`. Si cambia la pestaña, el visor se cierra (el diff es por sesión). Si `truncated`: la nota y el atajo al panel/terminal para el resto.
- No hay pestaña nueva ni cambio de layout: el bloque ya existe. A 390 px la lista y el parche scrollean **dentro** del bloque (`overflow: auto`), con el número de línea fijo; la página no gana scroll horizontal.
- Sin atajos nuevos en esta pieza: 0186 los propone; si se implementa primero, el botón puede recibir una tecla después.

## Tests

Unitarios (`serve/patch.rs`, nuevo módulo de la lib de `harpe-tui`, +5):
1. Recorte: 3.000 filas → 2.500, `truncated`, ruta a 300 y fila a 400 con `…`, y una fila `. recortado` en el archivo cortado.
2. Saneado: `\r` fuera, controles C0 (salvo tab) a espacio, sin afectar UTF-8; `notes` acotadas a 5 y 120.
3. `collect` real en un repo temporal: modificado con líneas y números reales, no seguido como `added` con preview, binario como `binary` sin filas, estados en minúsculas.
4. Caché: segunda llamada dentro de 5 s no vuelve a correr git (contador de corridas); después de `REFRESH`, sí.
5. Sesión→directorio: gana `worktree`, luego `repo`, luego `cwd`, luego el root atribuido; sin ninguno, `sin directorio`; un id desconocido no resuelve.

HTTP (`tests/serve.rs`, +3):
6. `/api/diff?session=<id>` sin token → 401; con token → 200, `harpe-diff/v1`, archivos y filas del repo temporal sucio, con `+1`/`−1`; el cuerpo no contiene la ruta absoluta del temporal ni el token.
7. `session` desconocido → 404; `POST` → 405; una sesión sin directorio → 200 `available:false` con `reason`.
8. `/api/state` sigue en 200, sin clave de parche y con los campos de 0182/0183/0184/0185 intactos después de llamar a `/api/diff`.

UI (`tests/home_ui.rs`, +3):
9. Repo sucio: el resumen muestra `ver diff`; tras el clic aparecen la lista de archivos y la línea agregada con su número, y `+1 −1`.
10. Repo limpio: `sin cambios`, sin botón; una sesión fuera de todo proyecto: `sin directorio` y sin botón.
11. A 390 px el parche scrollea dentro del bloque sin scroll horizontal en la página, y **el poll no borra el visor**: tras esperar más de un ciclo de 5 s, el archivo sigue abierto.

Targets: **159 hoy → 159**. Módulo nuevo dentro de la lib y tests en archivos existentes.

## Verificación (Windows, PTY real)

1. `cargo test -p harpe-tui --lib serve::patch` + `cargo test -p harpe-tui --test serve --test home_ui` y `target/verify-all.ps1` en 159.
2. Sesión en el proyecto B con un archivo modificado, uno nuevo, un renombre y un binario: `ver diff` lista los cuatro con su estado; el modificado muestra las líneas con número y el nuevo su preview.
3. Parche grande (~3.000 líneas): se corta en 2.500 con la nota, en menos de ~300 ms la primera vez y casi instantáneo dentro de los 5 s.
4. `.git/index` sin cambios de mtime después de abrir el diff (la prueba de `--no-optional-locks`).
5. El cuerpo no tiene rutas absolutas, remotos ni el token; sin token 401; `POST` 405.
6. Una sesión creada por la CLI contra un daemon viejo: `sin directorio`; una creada desde la página en B: el diff de B aunque `serve` se haya reiniciado (atribución por `cwd`, 0184).
7. 390 y 720 px: la lista y el parche scrollean dentro del bloque; el resto de la home sin cambios; 0182–0185 sin regresiones.

## Alcance explícito

- Sin escritura de git: ni `fetch`, ni `checkout`, ni stage; sólo `status` y `diff` de lectura.
- Sin diff entre commits, ramas o PRs: es el cambio sin commitear de la sesión (lo que se congela/acusa).
- Sin anotaciones ni comentarios por línea (eso es el mux y otra pieza); sin exportar.
- Sin polling del parche ni botón en `/api/state`: sólo bajo demanda.
- Sin paginación por archivo en el servidor: el recorte es por topes y se navega en el cliente.
- Sin tocar daemon, protocolo, `/config`, `bots.json`, esquemas, flags ni dependencias.
- Sin autenticación nueva: el guard y el token existentes; el contenido del diff tiene la misma exposición que `/api/file` y que el visor del mux (rutas operativas ya filtradas por `collect`).

## Compatibilidad

- **Nuevo endpoint y esquema** (`harpe-diff/v1`); `/api/state` no cambia (`harpe-web/v1` intacto). Ningún cliente viejo se rompe.
- Sin cambios en el daemon ni en el protocolo: `SessionInfo.cwd` ya existe desde 0184; un daemon viejo sólo deja `sin directorio` cuando no hay atribución.
- Sin flags nuevos: leer no requiere `--allow-*`. El `--no-optional-locks` del `collect` compartido no cambia la salida, sólo evita que git escriba el índice.
- `bots.json`, `/config` y el layout no se tocan.

## Consecuencias

- El circuito de revisión se cierra en la home: se ve el cambio, se congela y se acusa sin cambiar de superficie; el mux sigue disponible para anotar y editar.
- El costo no entra al poll: se paga al abrir el visor, con caché de 5 s y topes que dejan entrar una feature típica entera.
- El parche no trae rutas absolutas, remotos ni tokens; la única ruta posible la resuelve el servidor desde la sesión.
- Queda fuera, explícito: escribir git, diff entre refs, anotaciones, paginación y cualquier cambio de daemon o protocolo.
