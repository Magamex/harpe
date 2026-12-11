# Shared helpers for Harpe's local test scripts.
# They only write under target/, which git already ignores.
$ErrorActionPreference = 'Stop'

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$TargetDir = Join-Path $RepoRoot 'target'
# State stays under target/; binaries follow CARGO_TARGET_DIR when set, just
# like cargo does. Useful when target/release/harpe.exe is still open.
$BinaryDir = if ($env:CARGO_TARGET_DIR) { Join-Path $env:CARGO_TARGET_DIR 'release' } else { Join-Path $TargetDir 'release' }
$LastIdFile = Join-Path $TargetDir 'harpe-last-id'
$PidFile = Join-Path $TargetDir 'harped.pid'
$LogFile = Join-Path $TargetDir 'harped.log'
$DefaultPipe = '\\.\pipe\harpe'

# Cargo writes ordinary progress lines to stderr. Windows PowerShell turns any
# native stderr into a terminating error while ErrorActionPreference is Stop,
# so keep the strict mode for PowerShell calls but relax it around cargo.
function Invoke-Cargo {
    param([string[]]$Arguments)

    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        & cargo @Arguments | Out-Host
        return $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $previous
    }
}

# Node warnings also go to stderr; same relaxation as cargo.
function Invoke-Node {
    param([string[]]$Arguments)

    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        & node @Arguments | Out-Host
        return $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $previous
    }
}

function Get-Binary {
    param([string]$Name, [switch]$Rebuild)

    $path = Join-Path $BinaryDir "$Name.exe"
    if ($Rebuild -or -not (Test-Path $path)) {
        Push-Location $RepoRoot
        try {
            Write-Host "building $Name (release)..."
            $code = Invoke-Cargo @('build', '--release')
            if ($code -ne 0) { throw 'cargo build --release failed' }
        } finally {
            Pop-Location
        }
    }
    return $path
}

function Resolve-Pipe {
    param([string]$Pipe)
    if ($Pipe) { return $Pipe }
    return $DefaultPipe
}

function Test-Daemon {
    param([string]$Harpe, [string]$Pipe)

    # Windows PowerShell turns native stderr into a terminating error when
    # ErrorActionPreference is Stop. Suppress it while probing the pipe.
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        & $Harpe server list --pipe $Pipe 2>$null | Out-Null
        return $LASTEXITCODE -eq 0
    } finally {
        $ErrorActionPreference = $previous
    }
}

function Wait-Daemon {
    param([string]$Harpe, [string]$Pipe, [int]$Tries = 40)

    for ($i = 0; $i -lt $Tries; $i++) {
        if (Test-Daemon $Harpe $Pipe) { return $true }
        Start-Sleep -Milliseconds 50
    }
    return $false
}

function Assert-Daemon {
    param([string]$Harpe, [string]$Pipe)

    if (-not (Test-Daemon $Harpe $Pipe)) {
        throw "no hay daemon en $Pipe; ejecuta .\scripts\start.ps1 primero"
    }
}

# Splits a single command line into tokens, keeping quoted arguments together.
# `-Command 'cmd.exe /c echo "hola mundo"'` becomes four tokens for the daemon.
function Split-CommandLine {
    param([string]$Line)

    $tokens = @()
    $current = ''
    $quote = [char]0
    for ($i = 0; $i -lt $Line.Length; $i++) {
        $char = $Line[$i]
        if ($quote -ne [char]0) {
            if ($char -eq $quote) {
                if ($i + 1 -lt $Line.Length -and $Line[$i + 1] -eq $quote) {
                    $current += $quote
                    $i++
                } else {
                    $quote = [char]0
                }
            } else {
                $current += $char
            }
        } elseif ($char -eq '"' -or $char -eq "'") {
            $quote = $char
        } elseif ([char]::IsWhiteSpace($char)) {
            if ($current -ne '') {
                $tokens += $current
                $current = ''
            }
        } else {
            $current += $char
        }
    }
    if ($current -ne '') { $tokens += $current }
    return $tokens
}

function Get-LastId {
    if (-not (Test-Path $LastIdFile)) {
        throw 'no saved id: run scripts\new.ps1 first or pass -Id'
    }
    $id = (Get-Content $LastIdFile -Raw).Trim()
    if (-not $id) { throw 'id file is empty' }
    return $id
}

function Set-LastId {
    param([string]$Id)

    New-Item -ItemType Directory -Force -Path $TargetDir | Out-Null
    Set-Content -Path $LastIdFile -Value $Id -NoNewline
}
