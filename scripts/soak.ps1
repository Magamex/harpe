param(
    [int]$Minutes = 60,
    [int]$Agents = 6,
    [int]$IntervalSeconds = 30,
    [switch]$Rebuild
)

# One-hour resilience check on a private pipe. Samples daemon memory, session
# liveness and monotonic byte counters; never touches the user's daemon.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harped = Get-Binary 'harped' -Rebuild:$Rebuild
$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$pipe = "\\.\pipe\harpe-soak-$suffix"
$csv = Join-Path $TargetDir "soak-$suffix.csv"
$log = Join-Path $TargetDir "soak-$suffix.log"
$proc = $null
$script:failures = 0
$deadline = (Get-Date).AddMinutes($Minutes)

function Write-Sample {
    param([string]$Phase, [string]$Detail)
    $line = "{0},{1},{2},{3}" -f (Get-Date -Format 'o'), $Phase, $Detail, $script:seconds
    Add-Content -Path $csv -Value $line
    Write-Host $line
}

try {
    New-Item -ItemType Directory -Force -Path $TargetDir | Out-Null
    Set-Content -Path $csv -Value 'time,phase,detail,elapsed_s'
    $proc = Start-Process -FilePath $harped `
        -ArgumentList @('serve', '--pipe', $pipe) `
        -PassThru -WindowStyle Hidden `
        -RedirectStandardError $log
    if (-not (Wait-Daemon $harpe $pipe)) { throw 'daemon did not start' }

    $script:seconds = 0
    $ids = @()
    for ($i = 1; $i -le $Agents; $i++) {
        $created = & $harpe server new --pipe $pipe -- cmd.exe /c "for /L %i in (1,1,3600) do @(ping -n 2 127.0.0.1 >nul & echo TICK_%i)"
        if ($LASTEXITCODE -ne 0) { throw "session $i did not start" }
        $ids += ($created | ConvertFrom-Json).id
    }
    Write-Sample 'start' "agents=$Agents minutes=$Minutes"

    $previous = @{}
    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Seconds $IntervalSeconds
        $script:seconds += $IntervalSeconds

        if ($proc.HasExited) { throw 'daemon exited during soak' }

        $listed = & $harpe server list --pipe $pipe | ConvertFrom-Json
        if ($LASTEXITCODE -ne 0) { throw 'session.list failed' }
        foreach ($info in $listed) {
            if (-not $info.alive) { throw "session $($info.id) died early" }
            if ($ids -notcontains $info.id) { throw 'unexpected session id' }
        }

        $total = 0
        foreach ($id in $ids) {
            $stats = & $harpe server stats --pipe $pipe $id | ConvertFrom-Json
            if ($LASTEXITCODE -ne 0) { throw "session.stats failed for $id" }
            if ($stats.total_bytes -lt 0) { throw 'negative byte counter' }
            if ($previous.ContainsKey($id) -and $stats.total_bytes -lt $previous[$id]) {
                throw "byte counter went backwards for $id"
            }
            $previous[$id] = $stats.total_bytes
            $total += $stats.total_bytes
        }

        $ws = [math]::Round($proc.WorkingSet64 / 1MB, 1)
        Write-Sample 'sample' "ws_mb=$ws total_bytes=$total"
        if ($ws -gt 512) { throw "daemon working set too high: $ws MB" }
    }
    Write-Sample 'done' 'soak finished'
} catch {
    Write-Sample 'error' $_.Exception.Message
    $script:failures++
} finally {
    if ($proc) {
        try {
            & $harpe server shutdown --pipe $pipe 2>$null | Out-Null
            if (-not $proc.WaitForExit(3000)) { $proc.Kill() }
        } catch {
            if (-not $proc.HasExited) { $proc.Kill() }
        }
    }
    Write-Host "soak log: $log"
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'SOAK OK'
exit 0
