param(
    [switch]$Rebuild
)

# End-to-end check for opt-in memory injection. Uses a private daemon pipe and
# a temporary store; it never writes AGENTS.md, global config or the user's daemon.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$pipe = "\\.\pipe\harpe-memory-inject-$suffix"
$work = Join-Path $TargetDir "memory-inject-$suffix"
$memDir = Join-Path $work 'memory'
$log = Join-Path $work 'daemon.log'
$proc = $null
$script:failures = 0

function Check {
    param([bool]$Ok, [string]$Label)
    if ($Ok) {
        Write-Host "  OK  $Label"
    } else {
        Write-Host "FAIL  $Label"
        $script:failures++
    }
}

function Session-Command {
    param([string]$Id)
    $listed = & $harpe server list --pipe $pipe | ConvertFrom-Json
    $session = $listed | Where-Object { $_.id -eq $Id } | Select-Object -First 1
    if ($null -eq $session) { return @() }
    return @($session.command)
}

try {
    New-Item -ItemType Directory -Force -Path $memDir | Out-Null
    Write-Host "memory injection check on $pipe"

    $agentsBefore = (Get-FileHash (Join-Path $RepoRoot 'AGENTS.md') -Algorithm SHA256).Hash

    $proc = Start-Process -FilePath $harpe `
        -ArgumentList @('server', 'serve', '--pipe', $pipe) `
        -PassThru -WindowStyle Hidden `
        -RedirectStandardError $log
    Check (Wait-Daemon $harpe $pipe) 'private daemon responds'

    & $harpe memory --dir $memDir init | Out-Null
    Check ($LASTEXITCODE -eq 0) 'memory store initialized'

    & $harpe memory --dir $memDir add `
        --title 'Usar sysinfo' --kind decision --why 'medir el arbol' `
        --body 'El daemon muestrea una vez por segundo.' | Out-Null
    Check ($LASTEXITCODE -eq 0) 'memory entry added'

    $created = & $harpe server new --pipe $pipe --memory-dir $memDir --memory-max-chars 500 `
        -- cmd.exe /c 'echo @harpe-memory@'
    Check ($LASTEXITCODE -eq 0) 'session.create with memory injection'
    $id = ($created | ConvertFrom-Json).id
    Check ([bool]$id) 'session id present'

    $command = @()
    for ($i = 0; $i -lt 50; $i++) {
        $command = Session-Command $id
        if ($command.Count -gt 0) { break }
        Start-Sleep -Milliseconds 100
    }
    $flat = $command -join "`n"
    Check ($flat -match 'Contexto de memoria de Harpe') 'digest is labelled as data'
    Check ($flat -match 'Usar sysinfo') 'digest carries a memory title'
    Check (-not ($command -contains '@harpe-memory@')) 'placeholder was replaced'
    $injected = $command | Where-Object { $_ -match 'Contexto de memoria' } | Select-Object -First 1
    Check ($injected.Length -le 500) 'injected prompt respects the character budget'

    $agentsAfter = (Get-FileHash (Join-Path $RepoRoot 'AGENTS.md') -Algorithm SHA256).Hash
    Check ($agentsBefore -eq $agentsAfter) 'AGENTS.md was not touched'
    Check (-not (Test-Path (Join-Path $memDir 'AGENTS.md'))) 'no instruction file was created'

    $emptyDir = Join-Path $work 'empty-memory'
    $emptyCreated = & $harpe server new --pipe $pipe --memory-dir $emptyDir `
        -- cmd.exe /c 'echo @harpe-memory@'
    Check ($LASTEXITCODE -eq 0) 'empty store is not an error'
    $emptyId = ($emptyCreated | ConvertFrom-Json).id
    $emptyCommand = @()
    for ($i = 0; $i -lt 50; $i++) {
        $emptyCommand = Session-Command $emptyId
        if ($emptyCommand.Count -gt 0) { break }
        Start-Sleep -Milliseconds 100
    }
    Check (($emptyCommand -join "`n") -match [regex]::Escape('@harpe-memory@')) 'empty store leaves the command unchanged'

    try {
        & $harpe server new --pipe $pipe --memory-dir $memDir -- cmd.exe /c 'echo hola' 2>&1 | Out-Null
    } catch { }
    Check ($LASTEXITCODE -ne 0) 'unsupported commands fail with an actionable error'

    & $harpe server new --help 2>$null | Out-Null
    Check ($LASTEXITCODE -eq 0) 'harpe server new --help'
} catch {
    Write-Host "FAIL  exception: $($_.Exception.Message)"
    $script:failures++
} finally {
    if ($proc) {
        try {
            & $harpe server shutdown --pipe $pipe 2>$null | Out-Null
            if (-not $proc.WaitForExit(2000)) { $proc.Kill() }
        } catch {
            if (-not $proc.HasExited) { $proc.Kill() }
        }
    }
    if (Test-Path $work) { Remove-Item -Path $work -Recurse -Force }
}

if ($script:failures -gt 0) {
    Write-Host "MEMORY INJECT CHECK FAILED: $script:failures checks"
    exit 1
}
Write-Host 'MEMORY INJECT CHECK OK'
exit 0
