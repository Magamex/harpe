# 0175 - Proyectos, árbol y visor de archivos (0.11)

Fecha: 2026-12-08
Estado: **decidida**; en implementación para 0.11.0

## Contexto

La visión del producto: un binario que abre terminales, bots para configurar o
crear, un árbol con los proyectos cargados y un lugar para ver archivos, para
trabajar cómodo con agentes. Hoy `harpe serve` ya trae terminal web
(`/terminal`, `/workspace`), bots y `/config`, estado/diff/flujo; falta el árbol
de proyectos y el visor.

## Decisión

1. **Proyectos cargados, sin archivo global.**
   - `harpe serve --project <ruta>` (repetible) agrega proyectos a la sesión.
   - Se incluyen automáticamente: el proyecto de `--dir` (su padre, el repo) y
     los `repo` de las sesiones vivas del daemon.
   - Se deduplican por raíz canónica; un proyecto inválido (no existe/no es
     directorio) se ignora y se reporta en `warnings`, no rompe el arranque.
   - No hay `projects.json` global: la lista es de la corrida, coherente con el
     producto local-first. Persistirla queda para otra pieza si hace falta.
2. **`GET /api/projects`** (token de la sesión, sólo GET):
   `{projects: [{id, name, root, sources}], warnings: []}`. `id` es estable
   dentro de la corrida (hash corto de la raíz); `name` es el basename.
3. **`GET /api/files?project=<id>&path=<rel>`**:
   - Lista un directorio del proyecto: `entries: [{name, path, dir, size}]`,
     ordenadas directorios primero y luego por nombre, máx. **500** entradas;
     error acotado si se supera.
   - Oculta `.git`; salta symlinks; no sigue `..`; `path` relativo al root.
   - Rechaza escapes con 403 y proyecto/path inexistente con 404. `path`
     vacío/`.` lista la raíz.
4. **`GET /api/file?project=<id>&path=<rel>`**:
   - Contenido de sólo lectura: máx. **256 KiB** (413 si supera), detección de
     binario (NUL o UTF-8 inválido) → `binary: true` y sin contenido; si no,
     `content` con el texto.
   - Mismas reglas de ruta segura y de symlinks; `GET` solamente.
5. **UI `/projects`**: página de sólo lectura con árbol a la izquierda y visor a
   la derecha. Cargar proyectos, expandir directorios bajo demanda, clic en un
   archivo lo muestra con números de línea (texto plano, sin resaltado ni
   edición); binario → aviso. Botones de refrescar. CSP estricta y todo el texto
   dinámico con `textContent`.
6. **Sin escritura**: esta pieza no escribe archivos, ni config, ni caché en
   disco. El guard/backup no interviene.
7. **Versión 0.11.0** después de verificar.

## Contrato de tests

- `serve`: `/api/projects` sin token 401, con token 200 y lista; un `--project`
  inválido va a `warnings`; dedupe de raíces.
- `/api/files`: lista raíz y subdirectorio; `.git` oculto; symlink saltado;
  `../../` y ruta absoluta → 403; proyecto inexistente → 404; tope 500.
- `/api/file`: texto pequeño con contenido exacto; archivo >256 KiB → 413;
  binario (NUL) → `binary: true`; escape → 403.
- `/projects` contiene el árbol y el visor; sin `--allow-write` no hay ningún
  botón de escritura (no hay escritura en esta pieza).
- No escritura: `providers.json`, `.harpe` y el proyecto quedan iguales tras
  listar/ver archivos.
- `verify-all` con el número real (157 o 158 si se agrega un archivo de test).

## Límites

- Sólo lectura: no editar/guardar, no crear/borrar archivos.
- Sin resaltado de sintaxis ni búsqueda dentro del archivo (candidatos después).
- Sin persistencia de proyectos entre corridas.
- Sólo paths dentro de cada proyecto; no hay navegación fuera de la raíz.
