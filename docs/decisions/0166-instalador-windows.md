# 0166 - Instalador Windows per-user (W3a)

Fecha: 2026-12-07
Estado: **decidida**; en implementación para la 0.7.0

## Contexto

La 0.6.0 se publicó con un zip portable y la instalación es manual: descomprimir
y agregar la carpeta al PATH del usuario (README). W3 pide instalador,
actualización y PATH. El dueño eligió:

- **EXE per-user** (no MSI): Inno Setup, `%LOCALAPPDATA%\Programs\Harpe`, sin
  admin, con entrada en "Aplicaciones instaladas" y desinstalador.
- **Actualización sólo de comprobación** en este ciclo (`harpe update --check`,
  sin descargar ni ejecutar nada).
- **Versión 0.7.0** para W3a + W3b.

Datos del entorno:

- `windows-latest` (Server 2025) ya trae **Inno Setup 6.7.1**; no hay que
  instalar nada en CI. En esta máquina de desarrollo está instalado **Inno Setup
  6.7.3 per-user** en `%LOCALAPPDATA%\Programs\Inno Setup 6`;
  `scripts/package-installer.ps1` lo encuentra ahí y la verificación local
  (instalación, PATH y desinstalación) pasó.
- El zip `harpe-v0.7.0-windows-x86_64.zip` sigue siendo el artefacto portable;
  el instalador lo envuelve, no lo reemplaza.
- No hay firma de código (eso es 1.0): SmartScreen puede avisar y se documenta.

## Decisión

1. **Script Inno Setup versionado**: `scripts/harpe.iss`.
   - `AppId` fijo (GUID estable, no regenerar entre versiones).
   - `DefaultDirName={localappdata}\Programs\Harpe`, `PrivilegesRequired=lowest`,
     `ArchitecturesAllowed=x64compatible`,
     `ArchitecturesInstallIn64BitMode=x64compatible`.
   - Copia el contenido exacto del zip: `harpe.exe`, `README.md`,
     `CHANGELOG.md`, `LICENSE-MIT`, `LICENSE-APACHE`, `docs/guia-inicio.md`.
   - No crea servicios, tareas programadas, accesos directos ni autoarranque.
     No escribe fuera de `{app}`, `HKCU\Environment` y el registro estándar de
     desinstalación.
   - **PATH de usuario**: agrega `{app}` al final si no está, comparando sin
     distinguir mayúsculas y sin duplicar; preserva el resto de entradas y las
     variables `%...%` sin expandir. El desinstalador quita **sólo** la entrada
     exacta que agregó y deja el resto del PATH como estaba. Nunca borra el
     valor `Path` completo.
   - No toca datos de usuario: los `.harpe/` de cada proyecto quedan intactos.
2. **Constructor**: `scripts/package-installer.ps1`.
   - Valida versión/CHANGELOG con `scripts/package.ps1 -CheckOnly` y exige el
     zip ya empaquetado (misma fuente de archivos).
   - Extrae el zip a una carpeta temporal de staging, localiza `iscc` (PATH o
     rutas estándar de Inno Setup 6) y compila con `/DVersion` y `/DSourceDir`.
   - Salida: `target/package/harpe-v<version>-windows-x86_64-setup.exe` y su
     `.sha256` (formato `hash  nombre`, igual que los demás artefactos).
   - Si `iscc` no está, falla con un mensaje accionable (qué instalar), no con
     un error de PowerShell.
3. **Verificación obligatoria en el propio script** (exit 1 si falla):
   - Snapshot de `HKCU\Environment\Path`.
   - Instalación silenciosa en una carpeta temporal:
     `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /DIR=<temp>`. Sin
     `/CURRENTUSER`: con `PrivilegesRequired=lowest` el usuario actual ya es el
     default e Inno no acepta ese flag sin
     `PrivilegesRequiredOverridesAllowed=commandline`.
   - `harpe.exe --version` desde la carpeta instalada == `harpe <version>`.
   - El PATH de usuario contiene la carpeta instalada después de instalar.
   - Desinstalación silenciosa (`unins000.exe /VERYSILENT ...`), con reintentos
     cortos: la carpeta desaparece y el PATH vuelve exactamente al snapshot.
   - Reinstalar sobre una instalación existente no duplica la entrada de PATH.
   - `finally`: restaurar `HKCU\Environment\Path` desde el snapshot aunque el
     chequeo falle, para no ensuciar la máquina.
   - Salida: `OK <setup>`, `SHA256 <hash>` y
     `verificado: instalación, PATH y desinstalación`.
4. **CI**:
   - `ci.yml` (Windows, después de `Release build`): `package.ps1` y
     `package-installer.ps1`. Así cada push valida instalar/desinstalar sin
     esperar a un tag.
   - `release.yml` (Windows, después de `Package`): el mismo paso; el job
     `release` ya publica `dist/*`, así que el `setup.exe` y su `.sha256` entran
     al release sin cambios extra.
5. **Versión**: `Cargo.toml`/`Cargo.lock` pasan a 0.7.0 y `CHANGELOG.md` abre
   `## [0.7.0]`. El tag `v0.7.0` y el release se hacen en un slice aparte,
   después de W3b y del veredicto del Tester.

## Contrato de tests (W3a)

- `scripts/package-installer.ps1` sale 0 sólo si instalar, PATH y desinstalar
  pasan; cualquier desvío es exit 1 con el detalle.
- Una instalación limpia **no** pide elevación (per-user, `lowest`).
- PATH: antes `X`, después `X;<dir>`, tras desinstalar exactamente `X`.
- El instalador no modifica archivos fuera de `{app}`, salvo
  `HKCU\Environment\Path` y el registro de desinstalación.
- El zip portable y `scripts/package.ps1` siguen funcionando igual; el
  instalador no cambia su contenido ni su hash.

## Límites

- Sin firma Authenticode ni auto-update (1.0). Sin winget en este slice: el
  manifiesto es una publicación externa posterior.
- Sin MSI, sin instalación por máquina, sin servicios.
- El instalador no descarga nada ni llama a la red.

## W3b (siguiente, decisión 0167)

`harpe update --check` de sólo lectura. Para no meter una pila TLS nueva, usa
`git ls-remote --tags` contra el repo público (git ya es dependencia del
producto): compara la versión actual con el mayor tag `vX.Y.Z`, muestra
`al día`/`disponible` y la URL del release; `--json` con schema
`harpe-update-check/v1`. No descarga ni escribe. Tests con un repo local
apuntado por una variable de entorno.
