param(
    [switch]$Rebuild,
    [switch]$KeepLog
)

# Non-interactive verification on a private pipe: never touches the user's daemon.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$pipe = "\\.\pipe\harpe-smoke-$suffix"
$log = Join-Path $TargetDir "harpe-smoke-$suffix.log"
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

try {
    Write-Host "smoke on $pipe"
    New-Item -ItemType Directory -Force -Path $TargetDir | Out-Null
    $proc = Start-Process -FilePath $harpe `
        -ArgumentList @('server', 'serve', '--pipe', $pipe) `
        -PassThru -WindowStyle Hidden `
        -RedirectStandardError $log
    Check (Wait-Daemon $harpe $pipe) 'daemon responds'

    $created = & $harpe server new --pipe $pipe -- cmd.exe /c 'echo esc interrupt & ping -n 8 127.0.0.1 >nul'
    Check ($LASTEXITCODE -eq 0) 'session.create'
    $id = ($created | ConvertFrom-Json).id
    Check ([bool]$id) 'session id present'

    $session = $null
    for ($i = 0; $i -lt 50; $i++) {
        $listed = & $harpe server list --pipe $pipe | ConvertFrom-Json
        $session = $listed | Where-Object { $_.id -eq $id } | Select-Object -First 1
        if ($session -and $session.state -eq 'Working') { break }
        Start-Sleep -Milliseconds 100
    }
    Check ($session.state -eq 'Working') "Working state detected (got: $($session.state))"
    Check ($session.needs_decision -eq $false) 'needs_decision is false'
    Check ($session.lines -ge 1) 'scrollback has lines'
    Check ($session.bytes -gt 0) 'output bytes counted'
    Check ($session.limit_lines -eq 10000) 'scrollback limit exposed'
    Check ($null -ne $session.PSObject.Properties['pid']) 'session pid exposed'
    Check ($null -ne $session.PSObject.Properties['usage']) 'resource snapshot exposed'

    for ($i = 0; $i -lt 20; $i++) {
        $listed = & $harpe server list --pipe $pipe | ConvertFrom-Json
        $session = $listed | Where-Object { $_.id -eq $id } | Select-Object -First 1
        if ($session.usage.memory_bytes -gt 0) { break }
        Start-Sleep -Milliseconds 250
    }
    Check ($session.usage.memory_bytes -gt 0) 'resource sampler reports memory'

    & $harpe agents --help 2>$null | Out-Null
    Check ($LASTEXITCODE -eq 0) 'harpe agents --help'

    & $harpe mux --help 2>$null | Out-Null
    Check ($LASTEXITCODE -eq 0) 'harpe mux --help'

    & $harpe mux --plain --help 2>$null | Out-Null
    Check ($LASTEXITCODE -eq 0) 'harpe mux --plain --help'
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
    if (-not $KeepLog -and (Test-Path $log)) { Remove-Item $log -Force }
}

if ($script:failures -gt 0) {
    Write-Host "SMOKE FAILED: $script:failures checks"
    exit 1
}
Write-Host 'SMOKE OK'
exit 0
