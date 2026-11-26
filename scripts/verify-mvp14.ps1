param(
    [string]$Pipe = '',
    [string[]]$Command = @('cmd.exe', '/c', 'opencode'),
    [switch]$KeepDaemon,
    [switch]$Rebuild
)

# Interactive verification for docs/decisions/0014. It never touches the
# default daemon: it starts its own private pipe, creates two throwaway
# sessions, opens the mux in both modes and shuts the private daemon down.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N').Substring(0, 8)
if (-not $Pipe) { $Pipe = "\\.\pipe\harpe-mvp14-$suffix" }
$log = Join-Path $TargetDir "harpe-mvp14-$suffix.log"
$proc = $null
$finished = $false

function Request-Shutdown {
    if ($proc -and -not $proc.HasExited) {
        & $harpe server shutdown --pipe $Pipe 2>$null | Out-Null
        if (-not $proc.WaitForExit(2000)) { $proc.Kill() }
    }
}

try {
    New-Item -ItemType Directory -Force -Path $TargetDir | Out-Null
    Write-Host "verification daemon on $Pipe"
    $proc = Start-Process -FilePath $harpe `
        -ArgumentList @('server', 'serve', '--pipe', $Pipe) `
        -PassThru -WindowStyle Hidden `
        -RedirectStandardError $log
    if (-not (Wait-Daemon $harpe $Pipe)) {
        throw "daemon did not respond on $Pipe; check $log"
    }

    $ids = @()
    foreach ($index in 1..2) {
        $arguments = @('server', 'new', '--pipe', $Pipe, '--cols', '100', '--rows', '35', '--')
        $arguments += $Command
        $json = & $harpe @arguments
        if ($LASTEXITCODE -ne 0) { throw "session $index creation failed" }
        $id = ($json | ConvertFrom-Json).id
        if (-not $id) { throw "session $index has no id: $json" }
        $ids += $id
    }

    $sampled = $false
    for ($attempt = 0; $attempt -lt 40; $attempt++) {
        $listed = & $harpe server list --pipe $Pipe | ConvertFrom-Json
        $sampled = @($ids | Where-Object {
            $sessionId = $_
            $session = $listed | Where-Object { $_.id -eq $sessionId } | Select-Object -First 1
            $session -and $null -ne $session.pid -and $session.usage.memory_bytes -gt 0
        }).Count -eq $ids.Count
        if ($sampled) { break }
        Start-Sleep -Milliseconds 250
    }
    if (-not $sampled) { throw "resource sampler did not report both sessions; check $log" }

    $group = 'verify:' + ($ids -join ',')
    Write-Host "sessions: $($ids -join ', ')"
    Write-Host 'Opening the normal mux; use Ctrl+Shift+Q to return.'

    & $harpe mux --pipe $Pipe --tab $group
    if ($LASTEXITCODE -ne 0) { throw 'harpe mux exited with error' }

    Write-Host 'Opening the tmux-pure mux; use Ctrl+Shift+Q to return.'

    & $harpe mux --plain --pipe $Pipe --tab $group
    if ($LASTEXITCODE -ne 0) { throw 'harpe mux --plain exited with error' }

    $finished = $true
} finally {
    if (-not $KeepDaemon -or -not $finished) {
        Request-Shutdown
        if (Test-Path $log) { Remove-Item $log -Force }
    }
}

if ($finished) {
    if ($KeepDaemon) {
        Write-Host "VERIFY MVP14 OK; daemon left running on $Pipe"
    } else {
        Write-Host 'VERIFY MVP14 OK'
    }
}
exit 0
