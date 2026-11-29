# 0021 — Flujo propio, slice 7: guardarraíles

Fecha: 2026-11-27
Estado: implementado; verificado y commiteado en `e9b89d7`

## Contexto

La sección 5.3 del documento base pide «lista de denegación de rutas sensibles,
backups antes de escribir configuración y un comando de diagnóstico de solo
lectura». La regla de desarrollo del repo añade «no tocar configuración global
del usuario sin confirmación explícita».

Los slices 0015–0020 dejaron memoria, inyección, tareas, recibos, estados y
instrucciones en archivos. El slice 0020 introdujo el único comando que puede
reescribir un archivo fuera del directorio `.harpe`: `harpe instructions install
--apply`. Este slice le pone límites explícitos y verificables.

## Decisión

1. **Denegación declarada, no implícita.** Nueva crate `harpe-guard` con dos
   tablas de datos (`DENIED_DIRS`, `DENIED_FILES`) y una razón por regla. Cubre
   `.git`, `.ssh`, `.aws`, `.kube`, `.docker`, `.gnupg`, `.config`, `.env*`,
   credenciales de red, tokens de npm/PyPI, claves SSH y certificados `*.pem`,
   `*.key`, `*.pfx`, `*.p12`. Las reglas aplican a cualquier componente del
   camino, con `/` o `\`, y se pueden imprimir con `harpe guard rules`.
2. **Límite del repositorio, con confirmación explícita.** `check_target`
   normaliza `.` y `..` sin tocar el filesystem y exige que el destino quede
   dentro de la raíz del repo. `--allow-outside` es la confirmación requerida
   para escribir deliberadamente fuera; **nunca** anula una ruta sensible. El
   mensaje de rechazo dice qué regla falló y qué bandera hace falta.
3. **Un backup antes de la primera sobrescritura.** `backup` copia el archivo
   existente a `<archivo>.harpe-backup` antes de escribir el bloque. Sólo se
   crea una vez: llamadas posteriores devuelven el mismo backup sin reemplazarlo,
   así que la versión original siempre se puede recuperar. La copia se publica
   con `.tmp` + `rename`, igual que el resto de los stores. No se borra nada.
4. **Diagnóstico de solo lectura.** `harpe guard --repo <raíz> check --file
   <ruta>...` imprime JSON con la ruta resuelta, `allowed`, la razón, si existe
   y si ya tiene backup. No crea directorios ni archivos: el check de extremo a
   extremo compara el árbol de archivos antes y después. `harpe guard rules`
   también es de solo lectura.
5. **Aplicado donde importa.** `harpe instructions install` llama a
   `require_safe` antes de leer o escribir, incluso en dry-run, y crea el backup
   sólo cuando hay `--apply` y el archivo existe. El resto de las herramientas
   siguen escribiendo únicamente dentro de sus directorios `.harpe`, con ids
   validados que no pueden escapar. No hay daemon, protocolo, hooks ni
   configuración global nuevos.
6. **Sin borrado ni restauración automática.** El guardarraíl no decide qué
   escribir, no restaura backups y no commitea. `--force` sirve sólo para
   reemplazar un bloque editado a mano; no abre la puerta a un bloque ajeno
   ni a una ruta denegada.

## Interfaz

```powershell
harpe guard rules
harpe guard check --file AGENTS.md --file .ssh/config
harpe guard --repo otra/raiz check --file ../fuera.md --allow-outside
harpe instructions install --file AGENTS.md --apply          # con backup
```

`--allow-outside` también existe en `harpe instructions install`.

## Alcance explícito

- La denegación es conservadora: un archivo legítimo llamado `credentials` o
  con extensión `.key` queda fuera. Se puede mover el destino; no hay lista de
  excepciones por archivo porque añadirla sería otro mecanismo que mantener.
- `--allow-outside` no es una excepción de secretos, sólo la confirmación de
  escribir fuera del repo.
- No se aplica la denegación a los directorios de datos `--dir` de memoria,
  tareas, recibos o instrucciones: esos stores ya validan ids y escriben dentro
  de su propio árbol. La pieza nueva ataca el único destino arbitrario.
- Sigue sin haber skills ni revisión por niveles o delegación.

## Tests

- `crates/harpe-guard/src/lib.rs`: 2 tests unitarios (un backup no es en sí una
  ruta sensible y la raíz `.` contiene sus hijos pero no `..`).
- `crates/harpe-guard/tests/guard.rs`: 6 contratos (tabla declarada y
  explicable, ambos separadores, límite del repo con y sin confirmación,
  backup preservado, diagnóstico sin escrituras, resultado serializable).
- `scripts/guard-check.ps1`: 29 checks de extremo a extremo con un repo bajo
  `target/`: reglas, diagnóstico sin escrituras, `--allow-outside`, denegación
  de `.ssh/config` y de una ruta externa, backup antes de sobrescribir, backup
  preservado en la segunda pasada, y comprobación de que el `AGENTS.md` y el
  HEAD del repo real no cambiaron.
- `scripts/instructions-check.ps1`: 3 checks nuevos para el backup previo y su
  preservación.
- `cargo test --workspace -j 1`: 205 passed, 0 failed (45 suites).
- `cargo fmt --all -- --check`: limpio.
- `cargo clippy --workspace --all-targets -- -D warnings`: sin errores nuevos.

## Verificación (Windows, 2026-11-27)

- `CARGO_TARGET_DIR` aislado en
  `C:\Users\mange\AppData\Local\Temp\opencode\harpe-verify-target-18`. No se
  tocó el `target/release` del repo, no se cerraron ventanas ni se reinició el
  daemon del pipe por defecto.
- Durante el desarrollo un script de verificación se colgó por un error en la
  función `Tree` de PowerShell (`$pending[1..0]` reinsertaba el directorio); se
  corrigió con una `Queue` y se detuvo sólo ese proceso. No afectó al código.
- Verificado y commiteado en `e9b89d7`.

## Consecuencias

- Escribir un archivo de instrucciones fuera del repo pide una bandera explícita;
  escribir dentro de `.ssh` o `.config` sigue estando prohibido aunque se pase.
- La primera vez que se instala un bloque queda una copia del archivo original
  al lado. Si la persona no la quiere, puede borrarla a mano.
- Siguiente pieza candidata: skills con convención verificada, o revisión por
  niveles y delegación (5.5), que siguen pendientes por falta de evidencia.
