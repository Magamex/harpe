# Prueba 5: one-hour resilience check with six real agents on a private pipe.
# Samples daemon working set, liveness and monotonic scrollback counters while
# sending harmless keystrokes (no Enter, so no model turn) to every session.
# Nothing is installed, the default daemon is untouched and no screen content
# or credentials reach the fixture.
param(
    [int]$Minutes = 60,
    [int]$IntervalSeconds = 30,
    [string]$HarpeExe = '',
    [switch]$Rebuild
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = if ($HarpeExe) { (Resolve-Path $HarpeExe).Path } else { Get-Binary 'harpe' -Rebuild:$Rebuild }

function Get-AgentExe {
    param([string]$Name)
    $found = Get-Command $Name -All -ErrorAction SilentlyContinue | Where-Object {
        $_.CommandType -eq 'Application' -and $_.Source -notlike '*.ps1'
    } | Select-Object -First 1
    if (-not $found) { throw "no se encontró $Name" }
    return $found.Source
}

function New-Rpc {
    param([string]$Name)
    $client = New-Object System.IO.Pipes.NamedPipeClientStream('.', $Name, [System.IO.Pipes.PipeDirection]::InOut)
    $client.Connect(5000)
    $writer = New-Object System.IO.StreamWriter($client, (New-Object System.Text.UTF8Encoding($false)))
    $writer.AutoFlush = $true
    $reader = New-Object System.IO.StreamReader($client, (New-Object System.Text.UTF8Encoding($false)))
    return @{ client = $client; writer = $writer; reader = $reader }
}

function Send-Rpc {
    param($Rpc, [hashtable]$Message)
    $json = ConvertTo-Json -InputObject $Message -Compress -Depth 20
    $Rpc.writer.WriteLine($json)
    $line = $Rpc.reader.ReadLine()
    if ($null -eq $line) { throw "sin respuesta del daemon para $($Message.method)$($Message.event)" }
    return ($line | ConvertFrom-Json)
}

function Post-Rpc {
    param($Rpc, [hashtable]$Message)
    $Rpc.writer.WriteLine((ConvertTo-Json -InputObject $Message -Compress -Depth 20))
}

function Close-Rpc {
    param($Rpc)
    $Rpc.writer.Dispose(); $Rpc.reader.Dispose(); $Rpc.client.Dispose()
}

function Write-Fixture {
    param($Result)
    $path = Join-Path $RepoRoot 'crates/harpe-server/fixtures/soak_agents.json'
    New-Item -ItemType Directory -Force -Path (Split-Path $path) | Out-Null
    $json = ($Result | ConvertTo-Json -Depth 20) + "`n"
    [System.IO.File]::WriteAllText($path, $json, (New-Object System.Text.UTF8Encoding($false)))
    Write-Host "tabla escrita en $path"
}

$suffix = [guid]::NewGuid().ToString('N').Substring(0, 8)
$pipe = "\\.\pipe\harpe-soakagents-$suffix"
$pipeName = $pipe -replace '^\\\\\.\\pipe\\', ''
$runDir = Join-Path $TargetDir "soak-agents-$suffix"
New-Item -ItemType Directory -Force -Path $runDir | Out-Null
$daemonLog = Join-Path $runDir 'daemon.log'
$daemon = $null
$result = $null

try {
    $daemon = Start-Process -FilePath $harpe -ArgumentList @('server', 'serve', '--pipe', $pipe) `
        -PassThru -WindowStyle Hidden -RedirectStandardError $daemonLog
    Start-Sleep -Milliseconds 600

    $control = New-Rpc $pipeName
    $commands = @(
        @{ name = 'claude'; exe = (Get-AgentExe 'claude'); count = 2 },
        @{ name = 'codex'; exe = (Get-AgentExe 'codex'); count = 2 },
        @{ name = 'opencode'; exe = (Get-AgentExe 'opencode'); count = 2 }
    )
    $ids = @()
    $commandCounts = [ordered]@{ claude = 0; codex = 0; opencode = 0 }
    foreach ($spec in $commands) {
        for ($i = 0; $i -lt $spec.count; $i++) {
            $argv = @($spec.exe)
            if ($spec.name -eq 'opencode') { $argv += '--standalone' }
            $created = Send-Rpc $control @{
                method = 'session.create'
                params = @{ command = $argv; cols = 100; rows = 30 }
            }
            $ids += [string]$created.id
            $commandCounts[$spec.name]++
        }
    }
    Write-Host "seis agentes iniciados en $pipe"

    $previous = @{}
    $wsSamples = @()
    $totalFirst = -1
    $totalLast = -1
    $monotonic = $true
    $losses = 0
    $samples = 0
    $deadline = (Get-Date).AddMinutes($Minutes)

    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Seconds $IntervalSeconds
        $samples++
        if ($daemon.HasExited) { throw 'el daemon salió durante la prueba' }

        $listed = Send-Rpc $control @{ method = 'session.list' }
        $active = @($listed | Where-Object { $ids -contains [string]$_.id -and $_.alive })
        if ($active.Count -ne 6) { $losses++; throw "sólo $($active.Count)/6 sesiones vivas" }

        $total = 0
        foreach ($id in $ids) {
            $stats = Send-Rpc $control @{ method = 'session.stats'; params = @{ id = $id } }
            $bytes = [int64]$stats.total_bytes
            if ($previous.ContainsKey($id) -and $bytes -lt $previous[$id]) {
                $monotonic = $false; $losses++
            }
            $previous[$id] = $bytes
            $total += $bytes
        }
        if ($totalFirst -lt 0) { $totalFirst = $total }
        $totalLast = $total

        $ws = [math]::Round($daemon.WorkingSet64 / 1MB, 1)
        $wsSamples += $ws

        # Ping every panel without Enter: visible redraw, no model turn.
        foreach ($id in $ids) {
            $attach = New-Rpc $pipeName
            Send-Rpc $attach @{ method = 'session.attach'; params = @{ id = $id } } | Out-Null
            $null = $attach.reader.ReadLine()
            $keys = [System.Text.Encoding]::UTF8.GetBytes('HARPEPING')
            Post-Rpc $attach @{
                event = 'input'
                data = [Convert]::ToBase64String($keys)
            }
            Start-Sleep -Milliseconds 250
            Post-Rpc $attach @{ event = 'detach' }
            Start-Sleep -Milliseconds 40
            Close-Rpc $attach
        }

        Write-Host ("sample {0}/{1}: alive=6 ws={2}MB bytes={3}" -f $samples, [math]::Floor($Minutes * 60 / $IntervalSeconds), $ws, $total)
    }
    Close-Rpc $control

    $endRpc = New-Rpc $pipeName
    $aliveEnd = @(Send-Rpc $endRpc @{ method = 'session.list' })
    Close-Rpc $endRpc
    $ok = $monotonic -and $losses -eq 0 -and $wsSamples.Count -ge 2 -and $totalLast -gt $totalFirst
    $ok = $ok -and ($wsSamples[-1] -le $wsSamples[0] + 16.0) -and (($wsSamples | Measure-Object -Maximum).Maximum -le 512.0)
    $ok = $ok -and ((($wsSamples | Measure-Object -Maximum).Maximum - ($wsSamples | Measure-Object -Minimum).Minimum) -le 64.0)

    $result = [ordered]@{
        schema = 'harpe-soak-agents/v1'
        generated = [DateTime]::UtcNow.ToString('o')
        minutes = $Minutes
        interval_seconds = $IntervalSeconds
        agents = 6
        commands = $commandCounts
        samples = $samples
        pings = $samples * 6
        memory_mb = [ordered]@{
            first = $wsSamples[0]
            last = $wsSamples[-1]
            min = ($wsSamples | Measure-Object -Minimum).Minimum
            max = ($wsSamples | Measure-Object -Maximum).Maximum
        }
        counters = [ordered]@{
            total_bytes_first = $totalFirst
            total_bytes_last = $totalLast
            monotonic = $monotonic
            losses = $losses
        }
        liveness = [ordered]@{
            alive_at_end = $aliveEnd.Count
            deaths = 6 - $aliveEnd.Count
        }
        verdict = if ($ok) { 'SOAK_AGENTS OK' } else { 'SOAK_AGENTS FAIL' }
    }
} catch {
    Write-Host "error: $($_.Exception.Message)"
    $result = [ordered]@{
        schema = 'harpe-soak-agents/v1'
        generated = [DateTime]::UtcNow.ToString('o')
        minutes = $Minutes
        interval_seconds = $IntervalSeconds
        agents = 6
        commands = [ordered]@{ claude = 0; codex = 0; opencode = 0 }
        samples = 0
        pings = 0
        memory_mb = [ordered]@{ first = 0; last = 0; min = 0; max = 0 }
        counters = [ordered]@{ total_bytes_first = 0; total_bytes_last = 0; monotonic = $false; losses = 1 }
        liveness = [ordered]@{ alive_at_end = 0; deaths = 6 }
        verdict = 'SOAK_AGENTS FAIL'
    }
} finally {
    if ($daemon -and -not $daemon.HasExited) {
        try {
            & $harpe server shutdown --pipe $pipe 2>$null | Out-Null
            if (-not $daemon.WaitForExit(3000)) { $daemon.Kill() }
        } catch {
            if (-not $daemon.HasExited) { $daemon.Kill() }
        }
    }
    if ($daemon) { $daemon.Dispose() }
    if ($result) { Write-Fixture $result }
}

if ($result.verdict -ne 'SOAK_AGENTS OK') { exit 1 }
Write-Host 'SOAK_AGENTS OK'
exit 0
