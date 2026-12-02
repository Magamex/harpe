# 0120 — Workflow de release

Fecha: 2026-12-02
Estado: implementado; verificado en lo verificable y commiteado en `2dcb06c`

## Contexto

`v0.1.0` está etiquetada (en `082d42c`, luego movida al commit final) y `0119`
dejó `scripts/package.ps1` armando el paquete de Windows (zip más `.sha256`, con
verificación de contenido, `--version` y checksum). No hay remote ni push: nada
se publicó y el dueño no quiere publicar por ahora.

El CI (`.github/workflows/ci.yml`) ya compila release en Windows, macOS y Ubuntu,
pero no empaqueta ni publica. Faltaba la maquinaria que, al empujar un tag `v*`,
compile en los tres sistemas, empaquete con el mismo criterio de `0119` y deje
artefactos y checksums listos.

Dos restricciones condicionaron el diseño: `package.ps1` sólo aceptaba Windows
x86_64 con `Compress-Archive`, y no hay máquina macOS ni Linux disponible, así
que el camino Unix se valida recién en la primera corrida del workflow.

## Decisión

1. **Disparador:** `push` de tags `v*` y `workflow_dispatch`. No corre en PR ni
   en push de ramas. La subida al release va con
   `if: startsWith(github.ref, 'refs/tags/v')`: una corrida manual sólo genera
   artifacts.
2. **Matriz:** `windows-latest`, `macos-latest` y `ubuntu-latest`, con
   `fail-fast: false`; la arquitectura se deriva del runner
   (`RuntimeInformation.OSArchitecture`) y se espera `x86_64` en Windows y Linux
   y `arm64` en macOS. Si GitHub cambia la imagen, el job se pone rojo en vez de
   subir un asset mal etiquetado. Build `cargo build --release --locked` con
   `dtolnay/rust-toolchain@stable`.
3. **Empaquetado:** un solo script, invocado con `shell: pwsh` en los tres
   runners (pwsh 7.4 o posterior viene preinstalado). `package.ps1` gana:
   - Seam de sistema operativo y arquitectura, y binario `harpe` o `harpe.exe`.
   - Windows: zip con `ZipFile.Open(..., Create)` y `CreateEntryFromFile`,
     entradas con `/` en vez de `Compress-Archive`, que escribe `\`.
   - macOS y Linux: `tar.gz` con `GZipStream` y
     `System.Formats.Tar.TarWriter`/`PaxTarEntry`, entradas con `/` y modos
     0755/0644 para conservar el bit de ejecución.
   - El mismo contenido y la misma raíz
     `harpe-v<version>-<os>-<arch>/`: binario, README, CHANGELOG, licencias y
     `docs/guia-inicio.md`.
   - Verificación por formato: el zip con `ZipFile.OpenRead` y lista exacta; el
     tar.gz con `tar -tzf` y `tar -xzf`; después `--version`, checksum
     recalculado y temporal borrado. Un fallo conserva el artefacto.
   - `-CheckOnly`: valida versión de `Cargo.toml`, `harpe --version` y el primer
     `## [<versión>]` del CHANGELOG sin empaquetar.
4. **Nombres:** `harpe-v0.1.0-windows-x86_64.zip`,
   `harpe-v0.1.0-macos-arm64.tar.gz` y `harpe-v0.1.0-linux-x86_64.tar.gz`, cada
   uno con su `.sha256` (`<hash>  <archivo>` más LF). El artifact de Actions es
   `harpe-<runner>`.
5. **Versión:** el tag sin la `v` se pasa con `-Version` y debe coincidir con
   `Cargo.toml`, `harpe --version` y el CHANGELOG. En `workflow_dispatch` no se
   pasa y se valida contra `Cargo.toml`. Consecuencia: no agregar
   `## [Unreleased]` al CHANGELOG.
6. **Publicación:** `upload-artifact` siempre; un job `release` separado, con
   `needs: package`, `runs-on: ubuntu-latest`, `if` de tag,
   `permissions: contents: write`, `download-artifact` con `pattern: harpe-*`,
   `merge-multiple: true` y `path: dist`; `softprops/action-gh-release@v2` con
   `files: dist/*`, `draft: true`, `generate_release_notes: false` y
   `fail_on_unmatched_files: true`. El borrador deja Publicar en manos del dueño.
7. **Permisos, concurrencia y caché:** `contents: write`;
   `concurrency: release-${{ github.ref }}` con `cancel-in-progress: false`; sin
   caché de cargo.
8. **Orden de pasos:** Build antes de Check version, porque `-CheckOnly` ejecuta
   el binario release y el script no compila.

## Alcance explícito

- No se publica nada y no se crea remote: el workflow queda inerte hasta que el
  dueño agregue remote y empuje un tag.
- Sin firma, notarización, attestations, SBOM ni escaneo.
- Sin instalador, MSI, scoop, winget, Homebrew ni Docker.
- Sin targets nuevos (Windows arm64, Linux musl, i686, universal2).
- No se toca `ci.yml` ni el producto; el único cambio de código es
  `scripts/package.ps1`.
- Sin modelo, hooks, configuración global ni dependencias de Rust nuevas.
- La verificación manual en macOS y Linux sigue declarada como pendiente: la
  matriz sólo prueba que compila, empaqueta y que el binario responde
  `--version`.

## Tests / contrato

- `verify-all` sigue en **111** y `Failed: 0`; no hay tests de Rust nuevos.
- Contrato del workflow: dispara sólo en `v*` y manual; `contents: write`;
  `fail-fast: false`; build `--locked`; `-CheckOnly` y `Package` con `-Version`
  sólo en tag; `upload-artifact` siempre; `release` separado, `needs: package`,
  `if` de tag, `download-artifact` con `pattern: harpe-*`, `merge-multiple` y
  `dist`, `files: dist/*`, `draft: true`; ningún paso de release dentro de la
  matriz.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings` y
  `build --release` en verde.

## Verificación (Windows, 2026-12-02)

- `-CheckOnly` → `CheckOnly OK: harpe 0.1.0`;
  `-CheckOnly -Version 9.9.9` → exit 1 y no crea `target/package`;
  `-CheckOnly -Version 0.1.0` → 0.
- `package.ps1` en PowerShell 5.1 → zip
  `harpe-v0.1.0-windows-x86_64.zip` (2.470.621 bytes) y `.sha256`, con hash
  `eba742c5ea7344d2ea2c0b75f5eff432a56e3fcb275aa1fd604fc0e57f52ff2b`; Python
  `zipfile` confirma 6 entradas, todas con `/` y la raíz correcta; extraído,
  `harpe.exe --version` → `harpe 0.1.0`; dos corridas con el mismo hash y sin
  residuos.
- Binario faltante → exit 1 con `falta …; compilá con cargo build --release` y
  el zip intacto (script UTF-8 con BOM).
- YAML válido con PyYAML; estructura exacta; `release` no corre en dispatch;
  `dist/*` matchea los 6 archivos y `fail_on_unmatched_files` no tiene patrones
  sin coincidencia.
- `verify-all` 111/111.

## Sin verificar

- La rama `tar.gz` (TarWriter/GZipStream, modos 0755/0644 y
  `tar -tzf`/`-xzf`) y el workflow real en macOS o Ubuntu: no hay máquina ni CI
  acá. Se confirmará en la primera corrida al publicar. macOS arm64 además
  bloquea binarios sin firma por Gatekeeper: el release debe indicar
  `xattr -d com.apple.quarantine harpe`; no hay notarización.

## Consecuencias

- La maquinaria de release queda lista y revisable sin publicar: un tag la
  ejecuta y hasta entonces no hace nada.
- Un solo script define versión, contenido y verificación; los tres sistemas
  producen el mismo contenido salvo formato (`zip` o `tar.gz`) y nombre del
  binario.
- El zip de Windows pasa a `ZipFile` con entradas `/`: compatible con lo
  verificado y legible desde Unix.
- El `tar.gz` conserva el bit de ejecución; en macOS y Linux se usa sin
  `chmod +x`.
- El job `release` separado evita los globs sin coincidencia y las escrituras
  concurrentes al mismo borrador.
- `draft: true` mantiene la publicación en manos del dueño.
- El CHANGELOG no admite `## [Unreleased]` mientras el script exija la versión
  publicada como primer encabezado.
- La verificación manual de macOS y Linux sigue pendiente y no la cubre esta
  pieza.
