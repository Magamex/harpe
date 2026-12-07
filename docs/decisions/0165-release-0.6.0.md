# 0165 — Release 0.6.0

Fecha: 2026-12-06
Estado: **publicada** en
<https://github.com/Magamex/harpe/releases/tag/v0.6.0> (repo público)

## Contexto

La 0.2.0 se preparó en diciembre tras ODD/RDD, pero las fases 0.3–0.6 agregaron
terminal web, comandos, capas, configuración, workflow, bots y verificación web.
El dueño eligió **subir a 0.6.0 y publicar** en vez de publicar todas esas
features como 0.2.0. El árbol queda en **44 piezas / 155 targets**.

## Decisión

1. **Versión 0.6.0.** `Cargo.toml` y `Cargo.lock` pasan de 0.2.0 a 0.6.0;
   `harpe --version` imprime `harpe 0.6.0`. El protocolo sigue en 1 y un daemon
   0.2.0 sigue siendo compatible; no hay migración de datos.
2. **CHANGELOG.** La sección `[No publicado]` pasa a `[0.6.0] — 2026-12-06` con
   las piezas de 0.3–0.6; la 0.2.0 queda como historial. Es la primera versión
   publicada después de `v0.1.0`.
3. **Paquete.** `scripts/package.ps1` sobre el release `0.6.0` produce un zip
   local de **3.916.711 bytes** con SHA-256
   `677cb8aa0ffb18251b2229e77c6aa1175bd8f80edb73fb52677b3bc3bb3a3a7b`. El
   release público usa los artefactos que construye CI, no ese zip local: el
   asset de Windows es `harpe-v0.6.0-windows-x86_64.zip` de **4.072.269 bytes**
   con SHA-256 `a7193928cf547c7602deca1ee041e575e672cd0520a8cb877a5bf05556af86ce`
   (verificado descargándolo y con `--version` → `harpe 0.6.0`). También hay
   `linux-x86_64.tar.gz` y `macos-arm64.tar.gz` con sus `.sha256`.
4. **D2 queda superada.** El paquete de 0.2.0 (decisión 0154) ya no corresponde
   al binario ni a los docs. El artefacto válido es el 0.6.0.
5. **D1 hecha.** El repo público se creó en
   <https://github.com/Magamex/harpe>, el remote es
   `https://github.com/Magamex/harpe.git`, el tag `v0.6.0` está empujado y el
   release se publicó el 2026-12-07 desde el borrador que dejó el workflow. El
   CI de `master` quedó rojo por lint multiplataforma y tests de `delegate` en
   Windows; se está corrigiendo por separado y **no bloquea** el release ya
   descargable.

## Verificación

- `cargo build --release --workspace` con `harpe 0.6.0`; `scripts/package.ps1`
  completo terminó con `OK …harpe-v0.6.0-windows-x86_64.zip`, el SHA-256 de
  arriba y `verificado: 6 archivos, --version y checksum`.
- `target/package` es el único lugar del artefacto; está ignorado por git.
- La suite completa se corre después del bump (155 targets) y antes de publicar.

## Publicación

1. Remote configurado a `https://github.com/Magamex/harpe.git`.
2. `gh` autenticado como `Magamex`.
3. Tag `v0.6.0` creado y empujado; el workflow `release.yml` construyó y
   empaquetó Windows, macOS y Linux y dejó el release en borrador.
4. El borrador se revisó, se le puso el cuerpo de release y se publicó con los
   seis assets (tres artefactos y sus `.sha256`).
5. El asset de Windows se descargó, se comparó su hash y se ejecutó
   `harpe --version` → `harpe 0.6.0`.
6. Pendiente de calidad: el CI de `master` sigue rojo por lint no-Windows y
   tests de `delegate` en Windows; se corrige en un slice aparte sin tocar el
   release. Si cambia el código, el release publicado no se reemplaza sin una
   decisión explícita.

## Límites

- El checksum protege integridad, no autenticidad; no hay firma ni SmartScreen
  reputation.
- macOS/Linux sólo se construyen y prueban en CI; la verificación manual sigue
  pendiente.
- No se publica 0.2.0 ni se reescribe su paquete.
- El zip local (`3.916.711`) y el asset de CI (`4.072.269`) no son el mismo
  archivo; el release publica el de CI. No hay firma ni reputación SmartScreen.
- El CI de `master` aún no está verde; se corrige después sin reemplazar el
  release.

La 0.6.0 deja **44 piezas** y **155 targets**.
