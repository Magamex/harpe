# 0147 — Endurecimiento del guard

Fecha: 2026-12-04
Estado: implementado; verificado y commiteado en `5fd6508` y `c0be192`

## Contexto

Una auditoría previa (`F1`–`F7`) del guard encontró dos clases de hueco: el
guard decidía con rutas léxicas, así que un junction o symlink podía apuntar
fuera del repo sin que la comparación lo notara, y varias escrituras propias del
mux/daemon no pasaban por el guard. También quedaron dos límites conscientes:
el filtro de secretos no cubre todo el contenido exportado y `backup`/`undo`
pueden leer a través de un backup enlazado.

Se arreglaron `F1`–`F5`; `F6` se documenta y `F7` queda como límite menor.

## Decisión

### S1 — resolver enlaces antes de decidir

1. **Resolución obligatoria:** el guard canonicaliza el repo y el ancestro
   existente más cercano del destino, y re-adjunta la cola que todavía no existe.
   Un prefijo `\\?\` de Windows se normaliza. Un repo que no se puede
   canonicalizar o un symlink roto son `Err`, no un fallback léxico.
2. **Contención sobre rutas resueltas:** `contained` compara las rutas reales;
   `allow_outside` sigue saltando sólo la frontera del repo, nunca una ruta
   sensible.
3. **Nombres que Windows recorta:** cada componente se compara después de quitar
   espacios y puntos finales, así `.env ` y `credentials.` se rechazan. En Unix
   esto sobre-deniega nombres que realmente terminan así: es deliberado, el guard
   falla cerrado.
4. **Un enlace con nombre inocente** también se evalúa por su destino resuelto,
   para que no pueda apuntar a `.ssh` o `.env`.
5. Tests nuevos `guard_links` 9/9; target 137 → 138.

### S2 — todas las escrituras propias con el guard

6. **Escrituras del mux:** `write_raw_log`, `relay::write` y
   `write_annotations` reciben el `repo` y llaman a `require_safe` **antes** de
   `create_dir_all`. Un `--profile-dir` fuera del repo ahora se rechaza al
   guardar log crudo, relevo o anotaciones; el flujo normal `.harpe` no cambia.
7. **Auditoría atómica:** el audit del daemon y el de delegate escriben con
   `.tmp` y `rename`; un fallo no deja una línea a medias.
8. **`tasks update` filtra secretos:** `--advance` y `--pending` pasan por
   `contains_secret` con el mismo mensaje que `plan`
   (`refusing to store a likely secret; redact the task`). Un update con
   `API_KEY=` falla y deja el `.md` byte-idéntico.
9. Target 138 → 139.

## Alcance explícito

- Sin teclas nuevas, `--json`, dependencias, daemon ni protocolo nuevos.
- El guard no se convierte en un sandbox: protege escrituras accidentales y
  enlaces, no a un proceso malicioso con los mismos permisos.
- No se cambia el formato del audit, del layout, de los ratios ni del handoff.
- El flujo normal dentro de `.harpe` conserva su comportamiento; sólo se rechaza
  lo que queda fuera o pasa por un enlace.

## Tests

- `guard_links` 9/9: junctions/symlinks, prefijo `\\?\`, espacios y puntos
  finales, enlace roto, repo ilegible, `allow_outside` y nombres inocentes que
  apuntan a rutas sensibles.
- `guarded_writes` 5/5: log crudo, relevo, anotaciones, rechazo de
  `--profile-dir` fuera y junction. `harpe-tasks` cubre `tasks update` con
  secreto; `harpe-delegate` y `harpe-server` cubren el audit atómico.
- `harpe-guard`, `harpe-tasks`, `harpe-delegate` y `harpe-server` verdes;
  `verify-all` **139/139**; `fmt`, clippy `-D warnings` y build release limpios.

## Verificación (Windows, 2026-12-04)

- Con `.harpe` junctioneado a `%TEMP%`,
  `harpe instructions install --file .harpe/x.md` sale 1 con el aviso
  `destino rechazado (...): la ruta queda fuera del repositorio; usa --allow-outside si es deliberado`
  y no crea nada fuera; sin junction funciona.
- PTY: `O` + `w` guardó un log de 49 B y su `.harpe-backup`; `G` + `w`,
  anotaciones de 241 B; `H`, un relevo de 522 B. Con `--profile-dir` fuera, el mux
  avisa el rechazo y no crea la carpeta.
- `tasks update` con `API_KEY=` falla y el `.md` queda byte-idéntico (mismo
  SHA-256); un update normal agrega la línea.
- `verify-all` 139/139 y árbol limpio.

## Consecuencias y límites

- El guard deja de decidir por texto: resuelve el ancestro real y compara ahí,
  así un junction no puede sacar una escritura del repo sin aviso.
- Todas las escrituras propias pasan por el mismo camino y el audit no deja
  líneas a medias; `tasks update` ya no guarda secretos.
- **F6, filtro de secretos:** cubre texto propio (memoria, `tasks plan`,
  instrucciones, skills, anotaciones, rename, `delegate outcome`); **no** filtra
  el diff exportado, la salida cruda del PTY ni los receipts. Es deliberado:
  filtrarlos mentiría sobre lo revisado.
- **F7:** `backup`/`undo` todavía pueden leer a través de un `.harpe-backup`
  symlinkeado; es lectura, no escritura, y quedó fuera de esta pieza.
- **El guard no es un sandbox:** no defiende contra un proceso malicioso con los
  mismos permisos.
- `cargo audit`, licencias transitivas y `cargo deny` no se pudieron correr sin
  red; queda dicho.
- Los tests de symlink de **archivo** en Windows se saltan si no hay privilegio
  para crearlo; el `rename` atómico es el mismo camino que corre en Unix/CI.
- Los avisos del mux son de una línea: un error largo del guard se recorta en el
  toast; el texto completo está en la CLI.
- `--profile-dir` fuera del repo ahora se rechaza al guardar log, relevo o
  anotaciones: es un cambio de comportamiento de `0.2`, no del flujo normal.
