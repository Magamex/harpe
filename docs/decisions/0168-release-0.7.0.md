# 0168 - Release 0.7.0

Fecha: 2026-12-07
Estado: **publicada** en
<https://github.com/Magamex/harpe/releases/tag/v0.7.0>

## Contexto

La 0.6.0 dejó el cockpit local completo (fases 0.3-0.6) y el CI en verde tras
una ronda de tests multiplataforma. La fase W arrancó con la decisión del dueño:
**W3 — instalador y actualización Windows**, en dos piezas:

- W3a: instalador Inno Setup per-user, sin admin (`docs/decisions/0166`).
- W3b: `harpe update --check` de sólo lectura (`docs/decisions/0167`).

El Tester dio FALLO parcial sobre W3b (URL en el texto y detección de remoto) y
marcó que `verify-all` no era determinista por `serve_ws`. Los desvíos se
corrigieron (incluida la serialización de `serve_ws` y una colisión de
temporales en `routing`) y el veredicto quedó cerrado con CI verde y
**156/156** targets.

## Decisión

1. **Versión 0.7.0.** `Cargo.toml`/`Cargo.lock` pasan a 0.7.0; `harpe
   --version` imprime `harpe 0.7.0`. El protocolo sigue en 1.
2. **Tag `v0.7.0`** sobre `7e2a69c` (docs del release) y workflow `Release`
   con Windows, Linux y macOS. Deja un borrador con los cuatro artefactos y sus
   `.sha256`; se publica con las notas de `docs/releases/0.7.0.md`.
3. **Artefactos publicados** (tamaño y SHA-256):

   | Archivo | Bytes | SHA-256 |
   |---|---:|---|
   | `harpe-v0.7.0-windows-x86_64-setup.exe` | 4.365.425 | `6cba660d1d6b8b4faaeb622bc7ebd1abfc4d732441e7a014274922a133186b00` |
   | `harpe-v0.7.0-windows-x86_64.zip` | 4.092.032 | `00c910ca8e4c315fe48c77286730f904050788e1779708131e2506ab32a2bba0` |
   | `harpe-v0.7.0-linux-x86_64.tar.gz` | 4.737.250 | `d1218e641f950980121c710c58af18b95bb671c2671e68c8ee6bc1033d716eaf` |
   | `harpe-v0.7.0-macos-arm64.tar.gz` | 4.278.613 | `b436e803bf4138144419ae61c9e238ee103e57300f9a0b266e5259bfe4f5bc06` |

4. **Instalador sin firma.** SmartScreen puede avisar; el checksum protege la
   integridad, no la autenticidad. Sin winget ni MSI en esta versión.
5. **Actualización sólo de comprobación.** `harpe update --check` no descarga,
   no escribe y no reemplaza el binario; auto-update queda para 1.0.
6. **CI con macOS Intel.** GitHub no asignó runners `macos-latest` (arm64) en
   cinco intentos ("job was not acquired"); por decisión del dueño el CI usa
   `macos-15-intel`. El workflow de release sigue construyendo `macos-arm64`
   con `macos-latest`, y ese job sí consiguió runner.

## Verificación

- CI `47891039222` (`8e770d2`): Windows, macOS Intel y Linux verdes, con
  `Package` + `Installer` verdes en Windows.
- Release `47893789198` (`v0.7.0`): los tres jobs de paquete y el job de
  release verdes; borrador con ocho assets (cuatro artefactos y sus
  `.sha256`).
- Asset Windows descargado del borrador: zip y setup con SHA-256 idéntico al
  `.sha256`; el `harpe.exe` del zip imprime `harpe 0.7.0`.
- El `setup.exe` publicado se instaló en limpio (sin elevación) en
  `%LOCALAPPDATA%\Programs\Harpe`, imprimió `harpe 0.7.0`, agregó la carpeta al
  PATH y, tras desinstalar, el PATH volvió **exactamente** al valor previo y no
  quedaron archivos, claves ni entradas.
- `verify-all` local: **156/156**; `serve_ws` 20/20; `update` 7/7 y
  `update_check` 7/7.

## Límites

- Sin firma Authenticode, sin auto-update, sin winget ni MSI.
- macOS/Linux siguen sin verificación manual (D3) y el remoto/móvil sigue
  congelado (fase C).
- La instalación per-user no toca los `.harpe/` de los proyectos.
