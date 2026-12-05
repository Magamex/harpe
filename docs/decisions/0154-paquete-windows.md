# 0154 — Paquete Windows

Fecha: 2026-12-04
Estado: preparado y verificado localmente; no publicado

## Contexto

La 0.2.0 está cerrada en lo funcional, pero D1 sigue bloqueado: no hay remote ni
`gh auth`, así que no se creó el tag `v0.2.0` ni un release. D2 no debía esperar
a esa decisión para comprobar que el paquete Windows se puede construir y usar:
`scripts/package.ps1` ya existía y el workflow `release.yml` ya compilaba en
Windows, macOS y Ubuntu con un borrador de release en un tag `v*`.

Faltaba ejecutar el empaquetado completo sobre el binario release y verificar el
artefacto real, no sólo `-CheckOnly`. El resultado queda en `target/package`
(ignorado por git); no se publicó nada y el único tag público sigue siendo
`v0.1.0`.

## Decisión

1. **Se usa el empaquetado existente.** `scripts/package.ps1` construye el
   artefacto desde un binario release ya compilado: no compila, no descarga, no
   firma y no publica. `-CheckOnly` valida la versión de `Cargo.toml`, el
   `CHANGELOG.md` y el binario; la corrida completa genera el zip/tar.gz, el
   `.sha256` y verifica el contenido.
2. **Artefacto Windows local.** Se corrió completo sobre `harpe 0.2.0`:
   - `target/package/harpe-v0.2.0-windows-x86_64.zip`
   - SHA-256:
     `8cc8fad525dc3fdd9e5bc5295d3b6d9e52fe52bd0c853616728e3be0420ddc8b`
   - Peso: **2.938.490 bytes**.
   - `.sha256` de 98 bytes con el formato `<hash>  <archivo>`.
3. **Contenido exacto.** El zip tiene una raíz
   `harpe-v0.2.0-windows-x86_64/` con seis archivos: `harpe.exe` (8.202.240
   bytes), `README.md`, `CHANGELOG.md`, `LICENSE-MIT`, `LICENSE-APACHE` y
   `docs/guia-inicio.md`. No incluye `.git`, `.harpe`, `target` ni el código
   fuente.
4. **Verificación del artefacto.** El script compara las seis entradas, extrae
   el zip en un temporal, ejecuta `harpe.exe --version` y comprueba el checksum.
   La corrida terminó con `verificado: 6 archivos, --version y checksum`. Aparte
   se extrajo a otro temporal: `harpe.exe --version` devolvió `harpe 0.2.0` y
   `harpe keys` respondió; la CLI usa `harpe keys` sin subcomando.
5. **Empaquetar no es publicar.** El zip y el `.sha256` viven en
   `target/package`, no en un release. `release.yml` ya compila en
   Windows/macOS/Ubuntu, ejecuta `package.ps1` y deja un **borrador** en un tag
   `v*`, pero no se corrió el workflow ni se creó el tag. Sin remote y sin
   `gh auth`, D1 sigue pendiente.
6. **Sin instalador ni firma.** D2 deja un zip portable, no un MSI, winget ni un
   instalador. No hay firma de código: SmartScreen puede advertir y el checksum
   protege la integridad, no la autenticidad. No requiere administrador; los
   datos van a `.harpe/` del proyecto y el daemon es por usuario. Desinstalar es
   borrar la carpeta.

## Alcance

- Windows x86_64 es la única plataforma verificada a mano en esta pieza. El
  workflow construye macOS arm64 y Linux x86_64, pero no se ejecutaron ni se
  probaron aquí.
- El empaquetado no agrega targets, dependencias ni teclas: la cuenta sigue en
  **145 targets** y **34 piezas**. D2 no cambia código de producto.
- El zip es portable: no escribe en el registro, no instala servicios y no pide
  privilegios. El PATH del usuario es opcional y lo decide quien instala.
- El paquete incluye la documentación del momento; no es un snapshot firmado ni
  un canal de actualización.
- D1 (remote + `gh auth`, tag y release) sigue fuera de esta pieza.

## Tests y verificación (Windows, 2026-12-04)

- `scripts/package.ps1` completo (sin `-CheckOnly`) sobre `harpe 0.2.0`:
  `OK ...\harpe-v0.2.0-windows-x86_64.zip`, `SHA256
  8cc8fad525dc3fdd9e5bc5295d3b6d9e52fe52bd0c853616728e3be0420ddc8b` y
  `verificado: 6 archivos, --version y checksum`.
- Zip de 2.938.490 bytes con las seis entradas esperadas y `harpe.exe` de
  8.202.240 bytes.
- Extracción en un temporal: `harpe.exe --version` → `harpe 0.2.0`; `harpe keys`
  responde.
- El `.sha256` se comparó con `Get-FileHash -Algorithm SHA256`; el formato es
  `<hash>  <archivo>`.
- Sin red, sin tag nuevo, sin release y sin remote: no se publicó nada.
- No hay tests automáticos nuevos de D2; la verificación es del artefacto real.

## Consecuencias

- El paquete Windows queda listo para adjuntar al release cuando D1 se
  desbloquee; el checksum permite verificar la descarga.
- Un usuario puede usar Harpe sin compilar, con un zip portable y sin admin.
- El camino de compilación sigue siendo el verificado para desarrollo; el
  paquete no reemplaza `cargo build --release`.
- D2 no adelanta D1: el artefacto existe localmente, pero no hay URL pública,
  tag `v0.2.0` ni release.
- El zip incluye README, CHANGELOG, guía **y el binario**: su hash cambia si
  cambia esa documentación o el código. D1 debe ejecutar `package.ps1` con el
  árbol final y publicar el `.sha256` de esa corrida; cualquier slice posterior
  a la 0.2.0 (como 0.3a) ya deja el paquete actual desactualizado.
- macOS/Linux quedan construidos por CI, no verificados a mano en esta máquina.

## Límites

- **No es un instalador.** No hay MSI, winget, acceso directo, servicio ni
  desinstalador; es un zip que se extrae y se borra.
- **No está firmado.** SmartScreen puede avisar; el checksum detecta corrupción,
  no demuestra quién publicó el archivo.
- **No se publicó.** El zip y el `.sha256` están en `target/package`, ignorados
  por git; no hay release ni URL de descarga.
- **Sólo Windows x86_64 se probó a mano.** macOS y Linux dependen del CI y no se
  ejecutaron en esta verificación.
- **El binario no es estático ni universal.** Está atado a Windows x86_64 y a las
  dependencias de esa compilación.
- **La documentación del zip es una copia.** No se actualiza sola y no incluye
  decisiones ni scripts de desarrollo.
- **El PATH es opcional y manual.** No se modifica el registro ni el entorno del
  usuario automáticamente.
- **El daemon es por usuario.** El paquete no instala ni configura un servicio
  del sistema; cada usuario arranca el suyo.
