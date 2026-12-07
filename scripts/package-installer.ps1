param(
    [string]$Version
)

# Builds the per-user Windows installer from the already packaged zip and
# verifies install/PATH/uninstall. It never downloads anything and never asks
# for elevation. Keep this file UTF-8 with BOM for Windows PowerShell 5.1.
$ErrorActionPreference = 'Stop'

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$PackageRoot = Join-Path $RepoRoot 'target/package'
$staging = $null
$installDir = $null
$snapshot = $null
$snapshotExists = $false
$snapshotKind = $null
$snapshotTaken = $false

function Fail([string]$Message) {
    throw $Message
}

function Get-UserPath {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $false)
    if (-not $key) {
        return @{ Exists = $false; Value = $null; Kind = $null }
    }
    try {
        $value = $key.GetValue(
            'Path',
            $null,
            [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames
        )
        if ($null -eq $value) {
            return @{ Exists = $false; Value = $null; Kind = $null }
        }
        return @{
            Exists = $true
            Value = [string]$value
            Kind = $key.GetValueKind('Path')
        }
    } finally {
        $key.Close()
    }
}

function Set-UserPath([string]$Value, $Kind) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
    if (-not $key) {
        $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
    }
    try {
        $registryKind = if ($null -ne $Kind) {
            $Kind
        } else {
            [Microsoft.Win32.RegistryValueKind]::ExpandString
        }
        $key.SetValue('Path', $Value, $registryKind)
    } finally {
        $key.Close()
    }
}

function Remove-UserPath {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
    if (-not $key) {
        return
    }
    try {
        $key.DeleteValue('Path', $false)
    } finally {
        $key.Close()
    }
}

function Test-PathEntry([string]$Path, [string]$Entry) {
    if ($null -eq $Path) {
        return $false
    }
    $right = $Entry.Trim()
    while ($right.Length -gt 1 -and $right.EndsWith('\')) {
        $right = $right.Substring(0, $right.Length - 1)
    }
    foreach ($part in $Path.Split([char]';')) {
        $left = $part.Trim()
        while ($left.Length -gt 1 -and $left.EndsWith('\')) {
            $left = $left.Substring(0, $left.Length - 1)
        }
        if ([string]::Equals($left, $right, [StringComparison]::OrdinalIgnoreCase)) {
            return $true
        }
    }
    return $false
}

function Count-PathEntry([string]$Path, [string]$Entry) {
    if ($null -eq $Path) {
        return 0
    }
    $right = $Entry.Trim()
    while ($right.Length -gt 1 -and $right.EndsWith('\')) {
        $right = $right.Substring(0, $right.Length - 1)
    }
    $count = 0
    foreach ($part in $Path.Split([char]';')) {
        $left = $part.Trim()
        while ($left.Length -gt 1 -and $left.EndsWith('\')) {
            $left = $left.Substring(0, $left.Length - 1)
        }
        if ([string]::Equals($left, $right, [StringComparison]::OrdinalIgnoreCase)) {
            $count++
        }
    }
    return $count
}

try {
    $onWindows = [System.Runtime.InteropServices.RuntimeInformation]::IsOSPlatform(
        [System.Runtime.InteropServices.OSPlatform]::Windows
    )
    if (-not $onWindows) {
        Fail 'el instalador sólo se construye en Windows'
    }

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

    # The shared package checks enforce version, changelog and release binary.
    $package = Join-Path $PSScriptRoot 'package.ps1'
    $hostExe = (Get-Process -Id $PID).Path
    if (-not $hostExe) {
        $hostExe = 'powershell.exe'
    }
    $checkArgs = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $package, '-CheckOnly')
    if ($Version) {
        $checkArgs += @('-Version', $Version)
    }
    & $hostExe @checkArgs
    if ($LASTEXITCODE -ne 0) {
        Fail 'scripts/package.ps1 -CheckOnly falló'
    }

    $zip = Join-Path $PackageRoot "harpe-v$version-windows-x86_64.zip"
    if (-not (Test-Path -LiteralPath $zip)) {
        Fail "falta $zip; corré scripts/package.ps1 primero"
    }

    $staging = Join-Path $PackageRoot "_setup-$version"
    if (Test-Path -LiteralPath $staging) {
        Remove-Item -LiteralPath $staging -Recurse -Force
    }
    Expand-Archive -LiteralPath $zip -DestinationPath $staging -Force
    $sourceDir = Join-Path $staging "harpe-v$version-windows-x86_64"
    if (-not (Test-Path -LiteralPath (Join-Path $sourceDir 'harpe.exe'))) {
        Fail "el zip no contiene harpe-v$version-windows-x86_64/harpe.exe"
    }

    $iscc = $null
    $command = Get-Command iscc -ErrorAction SilentlyContinue
    if ($command) {
        $iscc = $command.Source
        if (-not $iscc) {
            $iscc = $command.Name
        }
    }
    if (-not $iscc) {
        foreach ($candidate in @(
            (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe'),
            'C:\Program Files (x86)\Inno Setup 6\ISCC.exe',
            'C:\Program Files\Inno Setup 6\ISCC.exe'
        )) {
            if (Test-Path -LiteralPath $candidate) {
                $iscc = $candidate
                break
            }
        }
    }
    if (-not $iscc) {
        Fail 'falta Inno Setup 6 (iscc); instalá https://jrsoftware.org/isdl.php o corré esto en CI'
    }

    $iss = Join-Path $PSScriptRoot 'harpe.iss'
    & $iscc @('/Qp', "/DVersion=$version", "/DSourceDir=$sourceDir", $iss)
    if ($LASTEXITCODE -ne 0) {
        Fail "iscc falló con exit $LASTEXITCODE"
    }

    $setup = Join-Path $PackageRoot "harpe-v$version-windows-x86_64-setup.exe"
    if (-not (Test-Path -LiteralPath $setup)) {
        Fail "iscc no produjo $setup"
    }
    $setupName = Split-Path -Leaf $setup
    $hash = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash.ToLowerInvariant()
    [System.IO.File]::WriteAllText(
        "$setup.sha256",
        "$hash  $setupName`n",
        (New-Object System.Text.UTF8Encoding($false))
    )

    $snapshot = Get-UserPath
    $snapshotExists = $snapshot.Exists
    $snapshotKind = $snapshot.Kind
    $snapshotTaken = $true

    $installDir = Join-Path $PackageRoot '_install-check'
    if (Test-Path -LiteralPath $installDir) {
        Remove-Item -LiteralPath $installDir -Recurse -Force
    }
    $install = Start-Process -FilePath $setup -Wait -PassThru -ArgumentList @(
        '/VERYSILENT',
        '/SUPPRESSMSGBOXES',
        '/NORESTART',
        ('/DIR="{0}"' -f $installDir)
    )
    if ($install.ExitCode -ne 0) {
        Fail "la instalación falló con exit $($install.ExitCode)"
    }

    $installedExe = Join-Path $installDir 'harpe.exe'
    if (-not (Test-Path -LiteralPath $installedExe)) {
        Fail "no existe $installedExe tras instalar"
    }
    $reported = (& $installedExe --version | Out-String).Trim()
    if ($reported -ne "harpe $version") {
        Fail "harpe --version devolvió '$reported'; se esperaba 'harpe $version'"
    }

    $after = Get-UserPath
    if (-not $after.Exists -or -not (Test-PathEntry $after.Value $installDir)) {
        Fail 'el PATH de HKCU no contiene la carpeta instalada'
    }

    $reinstall = Start-Process -FilePath $setup -Wait -PassThru -ArgumentList @(
        '/VERYSILENT',
        '/SUPPRESSMSGBOXES',
        '/NORESTART',
        ('/DIR="{0}"' -f $installDir)
    )
    if ($reinstall.ExitCode -ne 0) {
        Fail "la reinstalación falló con exit $($reinstall.ExitCode)"
    }
    $duplicates = Count-PathEntry (Get-UserPath).Value $installDir
    if ($duplicates -ne 1) {
        Fail "la entrada de PATH está duplicada ($duplicates) tras reinstalar"
    }

    $uninstaller = Join-Path $installDir 'unins000.exe'
    if (-not (Test-Path -LiteralPath $uninstaller)) {
        Fail "no existe $uninstaller"
    }
    $remove = Start-Process -FilePath $uninstaller -Wait -PassThru -ArgumentList @(
        '/VERYSILENT',
        '/SUPPRESSMSGBOXES',
        '/NORESTART'
    )
    if ($remove.ExitCode -ne 0) {
        Fail "la desinstalación falló con exit $($remove.ExitCode)"
    }

    $deadline = (Get-Date).AddSeconds(10)
    while ((Test-Path -LiteralPath $installDir) -and (Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 200
    }
    if (Test-Path -LiteralPath $installDir) {
        Fail "la carpeta $installDir no desapareció tras desinstalar"
    }

    $deadline = (Get-Date).AddSeconds(10)
    $restored = Get-UserPath
    while ((Get-Date) -lt $deadline) {
        $restored = Get-UserPath
        $ok = if ($snapshotExists) {
            $restored.Exists -and ($restored.Value -ceq $snapshot.Value)
        } else {
            (-not $restored.Exists) -or ($restored.Value -eq '')
        }
        if ($ok) { break }
        Start-Sleep -Milliseconds 200
    }
    if ($snapshotExists) {
        if (-not $restored.Exists -or $restored.Value -cne $snapshot.Value) {
            Fail 'el PATH de HKCU no volvió exactamente al snapshot'
        }
    } elseif ($restored.Exists -and $restored.Value -ne '') {
        Fail 'el PATH de HKCU quedó con contenido y antes no existía'
    }

    # Restore before the success exit; the finally block remains the safety net
    # for every failure path.
    if ($snapshotExists) {
        Set-UserPath $snapshot.Value $snapshotKind
    } else {
        Remove-UserPath
    }
    $snapshotTaken = $false

    Write-Host "OK $setup"
    Write-Host "SHA256 $hash"
    Write-Host 'verificado: instalación, PATH y desinstalación'
    exit 0
} catch {
    Write-Host "FALLO: $($_.Exception.Message)" -ForegroundColor Red
    exit 1
} finally {
    if ($snapshotTaken) {
        if ($snapshotExists) {
            Set-UserPath $snapshot.Value $snapshotKind
        } else {
            Remove-UserPath
        }
    }
    if ($staging -and (Test-Path -LiteralPath $staging)) {
        Remove-Item -LiteralPath $staging -Recurse -Force -ErrorAction SilentlyContinue
    }
    if ($installDir -and (Test-Path -LiteralPath $installDir)) {
        Remove-Item -LiteralPath $installDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}
