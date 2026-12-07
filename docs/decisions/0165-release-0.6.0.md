# 0165 — Release 0.6.0

Fecha: 2026-12-06
Estado: preparada localmente; publicación **bloqueada** por remote + `gh auth`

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
3. **Paquete Windows.** `scripts/package.ps1` sobre el release `0.6.0` produce
   `target/package/harpe-v0.6.0-windows-x86_64.zip` de **3.916.711 bytes** con
   SHA-256 `677cb8aa0ffb18251b2229e77c6aa1175bd8f80edb73fb52677b3bc3bb3a3a7b`,
   seis archivos (`harpe.exe`, README, CHANGELOG, dos licencias y la guía) y su
   `.sha256` de 98 bytes. Verifica las seis entradas, `harpe --version` y el
   checksum.
4. **D2 queda superada.** El paquete de 0.2.0 (decisión 0154) ya no corresponde
   al binario ni a los docs. El artefacto válido es el 0.6.0.
5. **D1 sigue bloqueada.** No hay remote configurado y `gh auth status` dice que
   no hay sesión. Sin eso no se puede crear el tag `v0.6.0`, empujar ni abrir el
   release. No se crea el tag local: se hace en D1 cuando exista remote.

## Verificación

- `cargo build --release --workspace` con `harpe 0.6.0`; `scripts/package.ps1`
  completo terminó con `OK …harpe-v0.6.0-windows-x86_64.zip`, el SHA-256 de
  arriba y `verificado: 6 archivos, --version y checksum`.
- `target/package` es el único lugar del artefacto; está ignorado por git.
- La suite completa se corre después del bump (155 targets) y antes de publicar.

## D1: qué falta

1. Configurar el remote de GitHub en `D:\test\harpe`.
2. Autenticar `gh` en esta máquina (`gh auth login`).
3. Crear y empujar el tag `v0.6.0`; el workflow `.github/workflows/release.yml`
   deja el release en borrador.
4. Adjuntar el zip y el `.sha256` de la corrida final, y verificar el borrador
   desde Windows.
5. Si cambia cualquier archivo empaquetado después del zip, volver a ejecutar
   `package.ps1`: el hash cambia.

## Límites

- El checksum protege integridad, no autenticidad; no hay firma ni SmartScreen
  reputation.
- macOS/Linux sólo se construyen y prueban en CI; la verificación manual sigue
  pendiente.
- No se publica 0.2.0 ni se reescribe su paquete.
- Sin remote ni `gh auth` no hay URL pública: el release no existe todavía.

La 0.6.0 deja **44 piezas** y **155 targets**.
