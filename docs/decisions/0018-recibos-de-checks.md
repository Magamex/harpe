# 0018 — Flujo propio, slice 4: recibos de checks automáticos

Fecha: 2026-11-26
Estado: implementado; verificado y commiteado en `e72a8c5`

## Contexto

La sección 5.2 del documento base pide «evidencia antes que confianza: cada
revisión deja un recibo verificable», y la 5.3 describe el recibo de revisión
por riesgo: congelar el candidato, correr checks y guardar hash, checks y
hallazgos, con la decisión final en manos humanas. La 5.5 aclara que lo primero
es memoria, estados y **recibos de checks automáticos**, y que la revisión por
niveles y la delegación van después.

Los slices 0015–0017 cerraron memoria, inyección y tareas. Este slice toma sólo
la parte pasiva: checks automáticos y su recibo. No hay revisores, niveles ni
candidatos congelados para un agente externo todavía.

## Decisión

1. **El candidato se congela con un hash.** `hash_paths` calcula SHA-256 sobre
   los nombres y bytes de los archivos cambiados, ordenados antes de hash. El
   CLI obtiene los paths de `git diff --name-only HEAD` y
   `git ls-files --others --exclude-standard`, y admite `--path` extra. Se
   calcula el hash de archivos existentes; los borrados se omiten porque no
   se pueden revisar. Se eligió hash de contenidos y no el texto del `git diff`
   para que el valor no dependa de la versión de git ni de su formato.
2. **Los checks son configuración plana del repo.** `.harpe/checks.json` con
   `{"checks":[{"name":"...","command":["prog","arg",...]}],"findings":["error[",...]}`.
   `command` es un vector: no hay shell intermedia, así que no hay inyección
   por comandos concatenados. `--config` y `--repo` permiten apuntar a otro
   sitio sin tocar nada global.
3. **El recibo es JSON legible y acotado.** `.harpe/receipts/<fecha>-<hash12>-<uuid8>.json`
   con `candidate`, `verdict` (`ok`, `fallo`, `sin checks`), contadores, y por
   check: nombre, comando, `exit_code`, duración, salida y hallazgos. La salida
   se corta en 4000 caracteres con marca `(truncado)`; los hallazgos se deducen
   de líneas que contienen los patrones configurados, máximo 20 líneas de 200
   caracteres. Sin índice: `list` escanea los `.json`.
4. **El fallo de un check no detiene a los demás.** Se registran todos y el
   recibo queda `fallo`. En cambio, un programa que no puede iniciarse o una
   configuración inválida falla antes de escribir nada, con mensaje accionable:
   eso es una mala configuración, no un resultado de revisión.
5. **Nadie decide por la persona.** El recibo es informativo. No hay commit,
   push, aprobación automática ni agente invocado. El check de extremo a extremo
   comprueba que `HEAD` es idéntico antes y después.
6. **Apagable por pieza.** Un array `checks` vacío produce `sin checks`: no se
   corre nada, pero queda constancia. Si el archivo no existe, falla con un
   mensaje que explica qué crear; no se generan archivos de configuración por
   defecto. No hay daemon, protocolo, hooks ni archivos de instrucciones.

## Interfaz

```powershell
harpe receipts --dir .harpe/receipts check --repo . --path archivo/nuevo.rs
harpe receipts --dir .harpe/receipts list
harpe receipts --dir .harpe/receipts show <id>
```

## Alcance explícito

- No hay niveles de revisión, lentes, revisor independiente ni recibo de
  delegación: siguen para después.
- No hay riesgo calculado con reglas editables todavía; el riesgo de la tarea
  vive en `harpe tasks` (`0017`) y no se mezcla con el recibo.
- No se miden tokens ni se compara el flujo con y sin él: eso es benchmarking,
  no evidencia de checks.
- Nueva dependencia directa: `sha2` 0.10 (MIT OR Apache-2.0), ya presente en el
  lockfile como transitiva de `termwiz`. No se agregó `hex`: los bytes se
  formatean con `std::fmt`. No hay dependencias GPL ni AGPL.

## Tests

- `crates/harpe-receipts/src/lib.rs`: 3 tests unitarios (hex y topes, fechas
  UTC, rutas relativas anidadas).
- `crates/harpe-receipts/tests/receipts.rs`: 8 tests de contrato (hash
  determinista y sensible al contenido, rutas que no escapan, topes de salida y
  hallazgos, check que pasa, check que falla sin detener los demás, JSON
  listable y mostrable, lista vacía, programa inexistente).
- `scripts/receipts-check.ps1`: 17 checks de extremo a extremo con el binario
  release, salida acotada, hash cambiante, findings, ids seguros, config
  ausente y `HEAD` sin cambios.
- `cargo test --workspace -j 1`: 169 passed, 0 failed (158 del slice anterior
  más 11 nuevos).
- `cargo fmt --all -- --check`: limpio.
- `cargo clippy --workspace --all-targets -- -D warnings`: exit 0 (sólo los dos
  warnings preexistentes del manifest).
- `receipts-check.ps1`: `RECEIPTS CHECK OK`; `tasks-check.ps1`: `TASKS CHECK OK`;
  `memory-check.ps1`: `MEMORY CHECK OK`; `memory-inject-check.ps1`:
  `MEMORY INJECT CHECK OK`; `smoke.ps1`: `SMOKE OK`.

## Verificación (Windows, 2026-11-26)

- `CARGO_TARGET_DIR` aislado en
  `C:\Users\mange\AppData\Local\Temp\opencode\harpe-verify-target-17`. No se
  tocó `target/release`, no se cerraron ventanas ni se reinició el daemon del
  pipe por defecto.
- Verificado y commiteado en `e72a8c5`.

## Consecuencias

- La pieza es ignorable: si no se crea `.harpe/checks.json`, `harpe` se comporta
  igual que antes.
- El siguiente slice natural son los estados derivados de archivos para la
  barra lateral. La revisión por niveles y la delegación siguen pendientes
  según la sección 5.5.
