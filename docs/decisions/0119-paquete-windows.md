# 0119 — Paquete Windows

Fecha: 2026-12-02
Estado: implementado; verificado y commiteado en `5bfab57`

## Contexto

`v0.1.0` quedó etiquetado como código y documentación, pero sin artefacto: quien
quisiera probarlo debía clonar y compilar. Para entregar algo reproducible hacía
falta un paquete local con el binario, las licencias y la guía, más un checksum
que permita comprobar la descarga. Además, el paquete debía poder demostrar que
el binario que contiene es la versión del manifiesto; por eso `harpe --version`
era prerrequisito y no un adorno.

## Decisión

1. **`harpe --version` y `-V` imprimen `harpe <versión>`.** Clap toma la versión
   del workspace y el comando no arranca daemon ni TUI. Un test nuevo
   (`crates/harpe-tui/tests/cli_version.rs`) fija ambas banderas y que stderr
   quede vacío; es el target 111.
2. **`scripts/package.ps1` arma el zip local.** Lee la versión de
   `[workspace.package]` en el `Cargo.toml` raíz; `-Version` es opcional y debe
   coincidir. Exige que el binario release ya exista (respeta
   `CARGO_TARGET_DIR`) y que `harpe --version` devuelva la versión esperada; no
   compila ni descarga nada.
3. **Contenido exacto.** Staging repetible en `target/package`, zip
   `harpe-v<versión>-windows-x86_64.zip` con `harpe.exe`, `README.md`,
   `CHANGELOG.md`, `LICENSE-MIT`, `LICENSE-APACHE` y `docs/guia-inicio.md`.
   El `.sha256` usa el formato `<hash>  <zip>` con LF.
4. **Se autoverifica.** Tras comprimir, expande el zip, exige esos 6 archivos
   exactos, ejecuta el `harpe.exe` empaquetado con `--version` y recalcula el
   checksum contra el `.sha256`. Un fallo deja el zip para inspección y sale con
   código distinto de cero.
5. **El CHANGELOG es parte del contrato:** la primera cabecera debe ser
   `## [<versión>]`, de modo que el paquete y el changelog no puedan divergir.
6. **Zip y no instalador.** Un instalador exigiría herramientas de empaquetado,
   decisiones de instalación y firma; el zip portable alcanza para probar el MVP
   y se verifica solo. No se publica nada: el script no sube, no firma y no
   toca ningún registry.
7. **Encoding del script:** UTF-8 con BOM, para que Windows PowerShell 5.1 lea
   bien los acentos del texto y de los mensajes.

## Alcance explícito

- Sólo Windows x86_64: el script falla en otro host en vez de fingir un paquete.
- No compila el binario, no descarga dependencias y no publica artefactos.
- No hay instalador, firma de código ni empaquetado para macOS/Linux.
- No se integra en CI ni en `verify-all`; es una acción local explícita.
- No cambia el protocolo, el daemon ni el formato de ningún archivo del
  producto.

## Tests

- `crates/harpe-tui/tests/cli_version.rs` NUEVO:
  `version_flags_print_the_workspace_version` comprueba `--version` y `-V` contra
  `CARGO_PKG_VERSION`, con salida correcta y sin stderr.
- Target nuevo: la suite pasa de 110 a 111 targets.
- El script se prueba con corridas reales, no con un target de test: no entra en
  la suite.

## Verificación (Windows, 2026-12-02)

- Corrida real: `harpe-v0.1.0-windows-x86_64.zip` de 2.470.448 bytes, sha256
  `2433737ab752a75bf1f0c8bfe8bd9592cfeae25316abd7435b60d31e00fd3340`; el zip
  contiene los 6 archivos, el `harpe.exe` extraído responde `harpe 0.1.0` y el
  checksum recalculado coincide.
- Dos corridas seguidas: `OK` las dos y el mismo hash, gracias al staging
  repetible.
- `-Version 9.9.9` falla sin tocar el zip; sin binario release falla con
  `compilá con cargo build --release`.
- `verify-all` 111/111 dos veces.
- Observación: un fallo transitorio de `memory_inject` se vio una vez y no se
  reprodujo en 6 corridas aisladas ni en los 2 `verify-all`; queda anotado como
  observación, no como brecha de esta pieza.

## Consecuencias

- El release deja de ser sólo código: hay un zip reproducible, con checksum y
  verificación interna, para probar Windows sin compilar.
- `harpe --version` queda cubierto por test y es la prueba que usa el paquete
  para no mentir sobre su contenido.
- El script no reemplaza la publicación: cuando exista un release público, el
  workflow tendrá que decidir subida, firma y notas.
- Mac y Linux siguen sin paquete; el seam de detección del host queda listo para
  una pieza futura.
