param(
    [string]$Version
)

# Builds the local Windows package from an already compiled release binary.
# It never compiles, downloads or publishes: the checks below fail instead.
$ErrorActionPreference = 'Stop'

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$PackageRoot = Join-Path $RepoRoot 'target\package'
$verifyPath = $null

function Fail([string]$Message) {
    throw $Message
}

try {
    # Host detection doubles as the seam for a future macOS/Linux package.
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
    if ($os -ne 'windows' -or $arch -ne 'x86_64') {
        Fail "esta pieza sólo empaqueta Windows x86_64 (host: $os/$arch)"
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

    # The binary must already exist; this script never builds it.
    $targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $RepoRoot 'target' }
    $binary = Join-Path (Join-Path $targetDir 'release') $binaryName
    if (-not (Test-Path -LiteralPath $binary)) {
        Fail "falta $binary; compilá con ``cargo build --release``"
    }

    $expectedVersion = "harpe $version"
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

    $baseName = "harpe-v$version-$os-$arch"
    $zipName = "$baseName.zip"
    $zipPath = Join-Path $PackageRoot $zipName
    $shaPath = "$zipPath.sha256"
    $stagingPath = Join-Path $PackageRoot $baseName
    $verifyPath = Join-Path $PackageRoot "_verify-$baseName"

    New-Item -ItemType Directory -Force -Path $PackageRoot | Out-Null
    foreach ($path in @($stagingPath, $verifyPath, $zipPath, $shaPath)) {
        if (Test-Path -LiteralPath $path) {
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
    $guide = Join-Path $RepoRoot 'docs\guia-inicio.md'
    if (-not (Test-Path -LiteralPath $guide)) {
        Fail 'falta docs/guia-inicio.md'
    }
    Copy-Item -LiteralPath $guide -Destination (Join-Path $stagingPath 'docs\guia-inicio.md')

    Compress-Archive -LiteralPath $stagingPath -DestinationPath $zipPath -CompressionLevel Optimal
    Remove-Item -LiteralPath $stagingPath -Recurse -Force

    $hash = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    $checksumLine = "$hash  $zipName`n"
    [System.IO.File]::WriteAllText(
        $shaPath,
        $checksumLine,
        (New-Object System.Text.UTF8Encoding($false))
    )

    # Verify the artifact itself: contents, --version and checksum.
    New-Item -ItemType Directory -Force -Path $verifyPath | Out-Null
    Expand-Archive -LiteralPath $zipPath -DestinationPath $verifyPath
    $verifyRoot = Join-Path $verifyPath $baseName
    if (-not (Test-Path -LiteralPath $verifyRoot)) {
        Fail "el zip no tiene la raíz $baseName/"
    }

    $expectedFiles = @(
        'harpe.exe',
        'README.md',
        'CHANGELOG.md',
        'LICENSE-MIT',
        'LICENSE-APACHE',
        'docs/guia-inicio.md'
    ) | Sort-Object
    $foundFiles = Get-ChildItem -LiteralPath $verifyRoot -Recurse -File | ForEach-Object {
        $_.FullName.Substring($verifyRoot.Length + 1).Replace('\', '/')
    } | Sort-Object
    $extra = Compare-Object -ReferenceObject $expectedFiles -DifferenceObject $foundFiles
    if ($extra) {
        Fail "contenido del zip inesperado: $($foundFiles -join ', ')"
    }

    $extracted = Join-Path $verifyRoot $binaryName
    $packaged = (& $extracted --version | Out-String).Trim()
    if ($packaged -ne $expectedVersion) {
        Fail "el harpe.exe empaquetado devolvió '$packaged'; se esperaba '$expectedVersion'"
    }

    $checksumFile = (Get-Content -Raw -LiteralPath $shaPath).TrimEnd()
    $recomputed = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($checksumFile -ne "$hash  $zipName" -or $recomputed -ne $hash) {
        Fail 'el checksum del zip no coincide con .sha256'
    }

    Remove-Item -LiteralPath $verifyPath -Recurse -Force

    Write-Host "OK $zipPath"
    Write-Host "SHA256 $hash"
    Write-Host 'verificado: 6 archivos, harpe.exe --version y checksum'
    exit 0
} catch {
    Write-Host "FALLO: $($_.Exception.Message)" -ForegroundColor Red
    if ($verifyPath -and (Test-Path -LiteralPath $verifyPath)) {
        Remove-Item -LiteralPath $verifyPath -Recurse -Force -ErrorAction SilentlyContinue
    }
    # Keep any zip for inspection, as the contract requires.
    exit 1
}
