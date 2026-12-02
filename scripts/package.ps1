param(
    [string]$Version,
    [switch]$CheckOnly
)

# Builds the local package from an already compiled release binary.
# It never compiles, downloads or publishes: the checks below fail instead.
# Keep this file UTF-8 with BOM: Windows PowerShell 5.1 reads it as ANSI
# otherwise and the accented messages break.
$ErrorActionPreference = 'Stop'

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$PackageRoot = Join-Path $RepoRoot 'target/package'
$verifyPath = $null

function Fail([string]$Message) {
    throw $Message
}

try {
    # Host detection: this is the seam for the macOS/Linux artifacts.
    $runtime = [System.Runtime.InteropServices.RuntimeInformation]
    $os = if ($runtime::IsOSPlatform([System.Runtime.InteropServices.OSPlatform]::Windows)) {
        'windows'
    } elseif ($runtime::IsOSPlatform([System.Runtime.InteropServices.OSPlatform]::OSX)) {
        'macos'
    } elseif ($runtime::IsOSPlatform([System.Runtime.InteropServices.OSPlatform]::Linux)) {
        'linux'
    } else {
        'unknown'
    }
    $arch = switch ($runtime::OSArchitecture.ToString()) {
        'X64' { 'x86_64' }
        'Arm64' { 'arm64' }
        'X86' { 'x86' }
        default { $runtime::OSArchitecture.ToString().ToLowerInvariant() }
    }
    $expectedArch = switch ($os) {
        'windows' { 'x86_64' }
        'linux' { 'x86_64' }
        'macos' { 'arm64' }
        default { '' }
    }
    if (-not $expectedArch -or $arch -ne $expectedArch) {
        Fail "host no soportado: $os/$arch; se espera windows/x86_64, linux/x86_64 o macos/arm64"
    }
    $binaryName = if ($os -eq 'windows') { 'harpe.exe' } else { 'harpe' }

    # Version comes from the workspace manifest; -Version only confirms it.
    $cargoToml = Get-Content -Raw -LiteralPath (Join-Path $RepoRoot 'Cargo.toml')
    $section = [regex]::Match(
        $cargoToml,
        '(?ms)^\[workspace\.package\]\s*(.*?)(?=^\[|\z)'
    ).Groups[1].Value
    $versionMatch = [regex]::Match($section, '(?m)^\s*version\s*=\s*"([^"]+)"')
    if (-not $versionMatch.Success) {
        Fail 'no pude leer [workspace.package] version de Cargo.toml'
    }
    $cargoVersion = $versionMatch.Groups[1].Value
    if ($Version -and $Version -ne $cargoVersion) {
        Fail "-Version $Version no coincide con Cargo.toml ($cargoVersion)"
    }
    $version = $cargoVersion
    $expectedVersion = "harpe $version"

    # The binary must already exist; this script never builds it.
    $targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $RepoRoot 'target' }
    $binary = Join-Path (Join-Path $targetDir 'release') $binaryName
    if (-not (Test-Path -LiteralPath $binary)) {
        Fail "falta $binary; compilá con ``cargo build --release``"
    }

    $reported = (& $binary --version | Out-String).Trim()
    if ($reported -ne $expectedVersion) {
        Fail "harpe --version devolvió '$reported'; se esperaba '$expectedVersion'"
    }

    $changelogPath = Join-Path $RepoRoot 'CHANGELOG.md'
    if (-not (Test-Path -LiteralPath $changelogPath)) {
        Fail 'falta CHANGELOG.md'
    }
    $changelog = Get-Content -Raw -LiteralPath $changelogPath
    $firstHeading = [regex]::Match($changelog, '(?m)^##\s+\[([^\]]+)\]')
    if (-not $firstHeading.Success -or $firstHeading.Groups[1].Value -ne $version) {
        Fail "CHANGELOG.md debe abrir con ## [$version]"
    }

    if ($CheckOnly) {
        Write-Host "CheckOnly OK: $expectedVersion"
        exit 0
    }

    $baseName = "harpe-v$version-$os-$arch"
    $extension = if ($os -eq 'windows') { 'zip' } else { 'tar.gz' }
    $artifactName = "$baseName.$extension"
    $artifactPath = Join-Path $PackageRoot $artifactName
    $shaPath = "$artifactPath.sha256"
    $stagingPath = Join-Path $PackageRoot $baseName
    $verifyPath = Join-Path $PackageRoot "_verify-$baseName"

    New-Item -ItemType Directory -Force -Path $PackageRoot | Out-Null
    foreach ($path in @($stagingPath, $verifyPath, $artifactPath, $shaPath)) {
        if ($path -and (Test-Path -LiteralPath $path)) {
            Remove-Item -LiteralPath $path -Recurse -Force
        }
    }

    New-Item -ItemType Directory -Force -Path (Join-Path $stagingPath 'docs') | Out-Null
    Copy-Item -LiteralPath $binary -Destination (Join-Path $stagingPath $binaryName)
    foreach ($file in @('README.md', 'CHANGELOG.md', 'LICENSE-MIT', 'LICENSE-APACHE')) {
        $source = Join-Path $RepoRoot $file
        if (-not (Test-Path -LiteralPath $source)) {
            Fail "falta $file en la raíz"
        }
        Copy-Item -LiteralPath $source -Destination (Join-Path $stagingPath $file)
    }
    $guide = Join-Path $RepoRoot 'docs/guia-inicio.md'
    if (-not (Test-Path -LiteralPath $guide)) {
        Fail 'falta docs/guia-inicio.md'
    }
    Copy-Item -LiteralPath $guide -Destination (Join-Path $stagingPath 'docs/guia-inicio.md')

    $expectedEntries = @(
        "$baseName/$binaryName",
        "$baseName/README.md",
        "$baseName/CHANGELOG.md",
        "$baseName/LICENSE-MIT",
        "$baseName/LICENSE-APACHE",
        "$baseName/docs/guia-inicio.md"
    ) | Sort-Object

    if ($os -eq 'windows') {
        # Windows PowerShell 5.1 does not load these assemblies automatically.
        if ($PSVersionTable.PSEdition -eq 'Desktop') {
            Add-Type -AssemblyName System.IO.Compression
            Add-Type -AssemblyName System.IO.Compression.FileSystem
        } else {
            Add-Type -AssemblyName System.IO.Compression.ZipFile -ErrorAction SilentlyContinue
        }
        $archive = [System.IO.Compression.ZipFile]::Open(
            $artifactPath,
            [System.IO.Compression.ZipArchiveMode]::Create
        )
        try {
            Get-ChildItem -LiteralPath $stagingPath -Recurse -File | ForEach-Object {
                $relative = $_.FullName.Substring($stagingPath.Length + 1).Replace('\', '/')
                [void][System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
                    $archive,
                    $_.FullName,
                    "$baseName/$relative",
                    [System.IO.Compression.CompressionLevel]::Optimal
                )
            }
        } finally {
            $archive.Dispose()
        }
    } else {
        # pwsh 7 only: System.Formats.Tar does not exist in Windows PowerShell
        # 5.1, and this branch never runs there.
        Add-Type -AssemblyName System.Formats.Tar
        $artifactStream = [System.IO.File]::Create($artifactPath)
        $gzip = [System.IO.Compression.GZipStream]::new(
            $artifactStream,
            [System.IO.Compression.CompressionMode]::Compress
        )
        $tar = [System.Formats.Tar.TarWriter]::new($gzip)
        try {
            Get-ChildItem -LiteralPath $stagingPath -Recurse -File | ForEach-Object {
                $relative = $_.FullName.Substring($stagingPath.Length + 1).Replace('\', '/')
                $entry = [System.Formats.Tar.PaxTarEntry]::new(
                    [System.Formats.Tar.TarEntryType]::RegularFile,
                    "$baseName/$relative"
                )
                $entry.Mode = if ($relative -eq $binaryName) {
                    # 0755: the packaged binary must stay executable.
                    [System.IO.UnixFileMode]::UserRead -bor
                    [System.IO.UnixFileMode]::UserWrite -bor
                    [System.IO.UnixFileMode]::UserExecute -bor
                    [System.IO.UnixFileMode]::GroupRead -bor
                    [System.IO.UnixFileMode]::GroupExecute -bor
                    [System.IO.UnixFileMode]::OtherRead -bor
                    [System.IO.UnixFileMode]::OtherExecute
                } else {
                    # 0644 for the documents.
                    [System.IO.UnixFileMode]::UserRead -bor
                    [System.IO.UnixFileMode]::UserWrite -bor
                    [System.IO.UnixFileMode]::GroupRead -bor
                    [System.IO.UnixFileMode]::OtherRead
                }
                $stream = [System.IO.File]::OpenRead($_.FullName)
                try {
                    $entry.DataStream = $stream
                    $tar.WriteEntry($entry)
                } finally {
                    $stream.Dispose()
                }
            }
        } finally {
            $tar.Dispose()
            $gzip.Dispose()
            $artifactStream.Dispose()
        }
    }
    Remove-Item -LiteralPath $stagingPath -Recurse -Force

    $hash = (Get-FileHash -LiteralPath $artifactPath -Algorithm SHA256).Hash.ToLowerInvariant()
    $checksumLine = "$hash  $artifactName`n"
    [System.IO.File]::WriteAllText(
        $shaPath,
        $checksumLine,
        (New-Object System.Text.UTF8Encoding($false))
    )

    # Verify the artifact itself: entries, --version and checksum.
    New-Item -ItemType Directory -Force -Path $verifyPath | Out-Null
    if ($os -eq 'windows') {
        $archive = [System.IO.Compression.ZipFile]::OpenRead($artifactPath)
        try {
            $foundEntries = $archive.Entries | ForEach-Object { $_.FullName } | Sort-Object
        } finally {
            $archive.Dispose()
        }
        [System.IO.Compression.ZipFile]::ExtractToDirectory($artifactPath, $verifyPath)
    } else {
        $foundEntries = & tar -tzf $artifactPath | ForEach-Object { $_.TrimEnd('/') } | Sort-Object
        if ($LASTEXITCODE -ne 0) {
            Fail "tar -tzf falló con exit $LASTEXITCODE"
        }
        & tar -xzf $artifactPath -C $verifyPath
        if ($LASTEXITCODE -ne 0) {
            Fail "tar -xzf falló con exit $LASTEXITCODE"
        }
    }

    $extra = Compare-Object -ReferenceObject $expectedEntries -DifferenceObject $foundEntries
    if ($extra) {
        Fail "contenido del paquete inesperado: $($foundEntries -join ', ')"
    }

    $verifyRoot = Join-Path $verifyPath $baseName
    if (-not (Test-Path -LiteralPath $verifyRoot)) {
        Fail "el paquete no tiene la raíz $baseName/"
    }

    $extracted = Join-Path $verifyRoot $binaryName
    $packaged = (& $extracted --version | Out-String).Trim()
    if ($packaged -ne $expectedVersion) {
        Fail "el $binaryName empaquetado devolvió '$packaged'; se esperaba '$expectedVersion'"
    }

    $checksumFile = (Get-Content -Raw -LiteralPath $shaPath).TrimEnd()
    $recomputed = (Get-FileHash -LiteralPath $artifactPath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($checksumFile -ne "$hash  $artifactName" -or $recomputed -ne $hash) {
        Fail 'el checksum del paquete no coincide con .sha256'
    }

    Remove-Item -LiteralPath $verifyPath -Recurse -Force

    Write-Host "OK $artifactPath"
    Write-Host "SHA256 $hash"
    Write-Host 'verificado: 6 archivos, --version y checksum'
    exit 0
} catch {
    Write-Host "FALLO: $($_.Exception.Message)" -ForegroundColor Red
    if ($verifyPath -and (Test-Path -LiteralPath $verifyPath)) {
        Remove-Item -LiteralPath $verifyPath -Recurse -Force -ErrorAction SilentlyContinue
    }
    # Keep any artifact for inspection, as the contract requires.
    exit 1
}
