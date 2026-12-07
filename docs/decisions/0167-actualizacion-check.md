# 0167 - `harpe update --check` (W3b)

Fecha: 2026-12-07
Estado: **decidida**; en implementación para la 0.7.0 (después de W3a)

## Contexto

W3 pide actualización. El dueño eligió **sólo comprobar**: saber si hay una
versión nueva y dónde, sin descargar, sin reemplazar el binario y sin
auto-update (eso queda para 1.0, con firma).

El producto ya depende de `git` para diff, review, delegación y worktrees, así
que no hace falta meter una pila TLS nueva (ureq/rustls) sólo para leer una
versión. `git ls-remote --tags` contra el repo público da los tags con el
transporte y la configuración que el usuario ya tiene.

## Decisión

1. **Comando**: `harpe update --check [--json]`.
   - No requiere daemon, no escribe archivos, no descarga artefactos.
   - Consulta `git ls-remote --tags --refs <remote>` con
     `GIT_TERMINAL_PROMPT=0` y un **timeout propio** (10 s) que mata el proceso;
     salida acotada (1 MiB) para no leer una respuesta absurda.
   - Remote por defecto: `https://github.com/Magamex/harpe.git`. La variable
     `HARPE_UPDATE_REMOTE` lo reemplaza (tests y espejos).
2. **Comparación**: sólo tags `vX.Y.Z` (sin prerelease); se toma el mayor por
   (major, minor, patch). `latest` es ese tag sin la `v`.
   - `update` si `latest > current`; `up_to_date` si son iguales;
     `local_newer` si `current > latest`; `unknown` si no hay tags válidos.
   - La versión actual sale de `env!("CARGO_PKG_VERSION")`.
3. **Salida de texto** (una línea, sin adornos):
   - `harpe 0.7.0 · última 0.7.1 · actualización disponible`
     + segunda línea con `https://github.com/Magamex/harpe/releases/tag/v0.7.1`.
   - `harpe 0.7.0 · última 0.7.0 · al día`.
   - `harpe 0.7.0 · última 0.6.0 · versión local más nueva`.
4. **JSON** (`--json`), schema `harpe-update-check/v1`:
   ```json
   {
     "schema": "harpe-update-check/v1",
     "current": "0.7.0",
     "latest": "0.7.1",
     "status": "update",
     "url": "https://github.com/Magamex/harpe/releases/tag/v0.7.1",
     "remote": "https://github.com/Magamex/harpe.git"
   }
   ```
   `latest` y `url` son `null` si no se pudo determinar.
5. **Exit codes**: 0 si la consulta se completó (incluido `up_to_date` y
   `unknown`); 2 si no se pudo comprobar (git ausente/falló, timeout, remote
   inválido), con un mensaje accionable en stderr y `error` en el JSON.
   Nunca 1: no hay veredicto de contenido, sólo consulta.
6. **Sin efectos**: no toca `.harpe`, no escribe caché ni last-check, no abre
   nada, no ejecuta el instalador. La comprobación se repite cuando el humano
   quiera.

## Contrato de tests

`crates/harpe-tui/tests/update_check.rs` (sin red, con repos locales):

- Repo con tags `v0.7.0` y `v0.7.1` → `update`, URL del tag mayor.
- Repo con `v0.7.0` y binario 0.7.0 → `up_to_date`.
- Repo con `v0.6.0` → `local_newer`.
- Repo sin tags y con tags inválidos (`v1.2`, `foo`, `v1.2.3-rc1`) → `unknown`
  (los inválidos se ignoran).
- `HARPE_UPDATE_REMOTE` a una ruta inexistente → exit 2, error claro.
- `--json` valida schema y campos; texto valida la línea.
- No escribe: el repo local queda con `git status` limpio y no aparece ningún
  archivo nuevo en el proyecto ni en `.harpe`.

## Límites

- No muestra el SHA-256 de los assets (eso vive en la página del release); el
  instalador y el zip ya publican su `.sha256`.
- Sin prereleases, sin canales (stable/beta), sin rate-limit propio (git).
- Sin descarga ni auto-update; eso queda para 1.0 con firma.
