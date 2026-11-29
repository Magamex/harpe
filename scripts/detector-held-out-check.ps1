<#
.SYNOPSIS
    Prueba 3: captures held-out OpenCode V2 sessions with aligned PTY bytes and
    plugin observations, then runs harpe-detector against them.

.DESCRIPTION
    Starts a private Harpe daemon, launches real OpenCode sessions in isolated
    directories with a local capture plugin (no npm install, no global config),
    records PTY output with timestamps over the JSON-RPC pipe, and merges the
    plugin log into a diagnostic recording with ground-truth labels declared
    by this script. The fixtures are written under crates/harpe-detector/fixtures.

    No model is called by this script; OpenCode is the only agent invoked.
#>
param(
    [string]$HarpeExe,
    [string]$OpenCodeExe,
    [string]$FixtureDir,
    [switch]$KeepTemp
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot

if (-not $HarpeExe) {
    $HarpeExe = Join-Path $repo 'target\release\harpe.exe'
    if (-not (Test-Path $HarpeExe)) {
        $HarpeExe = Join-Path $repo 'target\debug\harpe.exe'
    }
}
if (-not (Test-Path $HarpeExe)) {
    throw "harpe executable not found: $HarpeExe"
}
if (-not $OpenCodeExe) {
    $OpenCodeExe = 'C:\nvm4w\nodejs\node_modules\@opencode\cli\bin\opencode.exe'
    if (-not (Test-Path $OpenCodeExe)) {
        $cmd = Get-Command opencode.exe -ErrorAction SilentlyContinue
        if ($cmd) { $OpenCodeExe = $cmd.Source }
    }
}
if (-not (Test-Path $OpenCodeExe)) {
    throw "opencode executable not found: $OpenCodeExe"
}
if (-not $FixtureDir) {
    $FixtureDir = Join-Path $repo 'crates\harpe-detector\fixtures'
}
New-Item -ItemType Directory -Force -Path $FixtureDir | Out-Null

$pluginSource = Join-Path $PSScriptRoot 'detector-held-out\capture.js'
if (-not (Test-Path $pluginSource)) {
    throw "capture plugin not found: $pluginSource"
}

# Windows PowerShell 5.1 adds a UTF-8 BOM with -Encoding utf8. Node's JSON.parse
# rejects it and JSONL readers treat it as garbage, so write UTF-8 without BOM.
$utf8NoBom = New-Object System.Text.UTF8Encoding($false)
function Write-TextNoBom {
    param([string]$Path, [string]$Text)
    [System.IO.File]::WriteAllText($Path, $Text, $utf8NoBom)
}

$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$root = Join-Path $repo "target\detector-held-out\$stamp"
New-Item -ItemType Directory -Force -Path $root | Out-Null
$pipe = '\\.\pipe\harpe-detector-heldout-' + $PID
$pipeName = $pipe.Substring($pipe.LastIndexOf('\') + 1)

function Invoke-HarpeQuiet {
    param([string[]]$Arguments)
    try {
        & $HarpeExe @Arguments 2>$null | Out-Null
    } catch {
        # A daemon that is not running is the expected case for shutdown.
    }
}

$script:lineSeq = 0
$script:lastLabelState = $null
function New-RecordLine {
    param([uint64]$T, [hashtable]$Obj)
    $script:lineSeq++
    [pscustomobject]@{
        T    = $T
        Seq  = $script:lineSeq
        Json = (ConvertTo-Json -InputObject $Obj -Compress -Depth 20)
    }
}

function Get-LabelState {
    param($Entry)
    $kind = [string]$Entry.kind
    $payload = $Entry.payload
    if ($kind -eq 'event') {
        switch ([string]$payload.type) {
            'session.created'           { return 'Done' }
            'session.execution.started' { return 'Working' }
            'session.step.started'      { return 'Working' }
            'session.step.first-token'  { return 'Working' }
            'session.text.delta'        { return 'Working' }
            'session.reasoning.delta'   { return 'Working' }
            'session.usage.updated'     { return 'Working' }
            'session.tool.input.started'{ return 'Working' }
            'session.tool.called'       { return 'Working' }
            'session.tool.success'      { return 'Working' }
            'session.execution.succeeded' { return 'Done' }
            'session.idle'              { return 'Done' }
            'session.execution.failed'  { return 'Error' }
            'session.step.failed'       { return 'Error' }
        }
    } elseif ($kind -eq 'hook') {
        switch ([string]$payload.name) {
            'permission.evaluate' {
                if ([string]$payload.event.effect -ne 'allow') { return 'WaitingPermission' }
            }
            'session.retry' {
                if ($payload.event.decision.retry -eq $true) { return 'Retrying' }
            }
            'tool.execute.after' {
                $exit = $payload.event.result.metadata.exit
                if ($null -ne $exit -and [int]$exit -ne 0) { return 'Error' }
            }
        }
    }
    return $null
}

function Capture-Scenario {
    param(
        [string]$Name,
        [string]$Prompt,
        [uint64]$Base,
        [bool]$Deny,
        [bool]$Retry,
        [int]$Seconds,
        [switch]$ForceClose
    )

    $dir = Join-Path $root $Name
    $plugins = Join-Path $dir '.opencode\plugins'
    $capture = Join-Path $dir 'capture'
    New-Item -ItemType Directory -Force -Path $plugins | Out-Null
    New-Item -ItemType Directory -Force -Path $capture | Out-Null
    Copy-Item $pluginSource (Join-Path $plugins 'capture.js') -Force
    $config = @{ deny = $Deny; retry = $Retry } | ConvertTo-Json -Compress
    Write-TextNoBom -Path (Join-Path $capture 'config.json') -Text $config

    $t0 = [DateTimeOffset]::UtcNow
    $created = & $HarpeExe server new --pipe $pipe --cols 100 --rows 30 -- $OpenCodeExe --standalone --prompt $Prompt $dir
    if ($LASTEXITCODE -ne 0) { throw "server new failed for $Name" }
    $id = ($created | ConvertFrom-Json).id

    $stream = New-Object System.IO.Pipes.NamedPipeClientStream('.', $pipeName, [System.IO.Pipes.PipeDirection]::InOut)
    $stream.Connect(5000)
    $reader = New-Object System.IO.StreamReader($stream)
    $writer = New-Object System.IO.StreamWriter($stream)
    $writer.AutoFlush = $true
    $writer.WriteLine('{"jsonrpc":"2.0","id":1,"method":"session.attach","params":{"id":"' + $id + '"}}')

    $chunks = @()
    $deadline = [DateTimeOffset]::UtcNow.AddSeconds($Seconds)
    $pending = $reader.ReadLineAsync()
    while ([DateTimeOffset]::UtcNow -lt $deadline) {
        if (-not $pending.Wait(100)) { continue }
        $line = $pending.Result
        $pending = $reader.ReadLineAsync()
        if ($null -eq $line) { break }
        try { $frame = $line | ConvertFrom-Json } catch { continue }
        if ($frame.data) {
            $chunks += [pscustomobject]@{ Time = [DateTimeOffset]::UtcNow; B64 = [string]$frame.data }
        }
    }
    $stream.Dispose()

    $endTime = [DateTimeOffset]::UtcNow
    if ($ForceClose) {
        $stats = & $HarpeExe server stats --pipe $pipe $id | ConvertFrom-Json
        if ($stats.pid) {
            Stop-Process -Id ([int]$stats.pid) -Force -ErrorAction SilentlyContinue
        }
    } else {
        Invoke-HarpeQuiet @('server', 'close', '--pipe', $pipe, $id)
    }
    $endTime = [DateTimeOffset]::UtcNow
    Get-CimInstance Win32_Process -Filter "Name='opencode.exe'" |
        Where-Object { $_.CommandLine -like "*$Name*" } |
        ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }

    $records = @()
    $records += New-RecordLine $Base @{
        type = 'start'; t_ms = $Base; cols = 100; rows = 30
        command = @($OpenCodeExe, '--standalone', '--prompt', $Prompt)
    }
    foreach ($chunk in $chunks) {
        $t = [uint64][Math]::Round(($chunk.Time - $t0).TotalMilliseconds)
        $records += New-RecordLine ($Base + $t) @{
            type = 'output'; t_ms = ($Base + $t); data_b64 = $chunk.B64
        }
    }
    $endMs = [uint64][Math]::Round(($endTime - $t0).TotalMilliseconds)
    $records += New-RecordLine ($Base + $endMs) @{
        type = 'end'; t_ms = ($Base + $endMs)
    }

    $pluginLog = Join-Path $capture 'events.jsonl'
    $labels = @()
    if (Test-Path $pluginLog) {
        $entries = @(Get-Content $pluginLog | ForEach-Object { $_ | ConvertFrom-Json })
        foreach ($entry in $entries) {
            if (-not $entry.timestamp) { continue }
            $ts = [DateTimeOffset]::Parse([string]$entry.timestamp)
            $t = [uint64][Math]::Round(($ts - $t0).TotalMilliseconds)
            $records += New-RecordLine ($Base + $t) @{
                type = 'plugin_event'; t_ms = ($Base + $t)
                event = @{ kind = [string]$entry.kind; payload = $entry.payload }
            }
            $state = Get-LabelState $entry
            if ($state) {
                $labels += [pscustomobject]@{
                    T = ($Base + $t); Seq = $script:lineSeq; State = $state
                }
            }
        }
    }
    # The detector is a single continuous stream across scenarios, so a label
    # is only emitted when the declared state actually changes.
    foreach ($label in ($labels | Sort-Object -Property T, Seq)) {
        if ($label.State -ne $script:lastLabelState) {
            $records += New-RecordLine $label.T @{
                type = 'ground_truth'; at_ms = $label.T; state = $label.State
            }
            $script:lastLabelState = $label.State
        }
    }
    if ($ForceClose) {
        $records += New-RecordLine ($Base + $endMs) @{
            type = 'ground_truth'; at_ms = ($Base + $endMs); state = 'Closed'
        }
        $script:lastLabelState = 'Closed'
    }
    return $records
}

Invoke-HarpeQuiet @('server', 'shutdown', '--pipe', $pipe)
Start-Sleep -Milliseconds 200
$daemonLog = Join-Path $root 'daemon.log'
$daemon = Start-Process -FilePath $HarpeExe -ArgumentList @('server', 'serve', '--pipe', $pipe) -WorkingDirectory $root -PassThru -WindowStyle Hidden -RedirectStandardError $daemonLog
for ($i = 0; $i -lt 50; $i++) {
    Invoke-HarpeQuiet @('server', 'list', '--pipe', $pipe)
    if ($LASTEXITCODE -eq 0) { break }
    Start-Sleep -Milliseconds 100
}

$scenarios = @(
    @{ Name = 'happy';    Prompt = 'Responde solo HOLA.';                                      Deny = $false; Retry = $false; Seconds = 12; ForceClose = $false },
    @{ Name = 'permission'; Prompt = 'Crea el archivo permiso.txt con contenido OK usando la herramienta de escritura.'; Deny = $true; Retry = $false; Seconds = 14; ForceClose = $false },
    @{ Name = 'error';    Prompt = 'Usa la herramienta shell para ejecutar exit 7 y reporta el codigo.'; Deny = $false; Retry = $false; Seconds = 14; ForceClose = $false },
    @{ Name = 'retry';    Prompt = 'Responde solo HOLA.';                                      Deny = $false; Retry = $true;  Seconds = 12; ForceClose = $false },
    @{ Name = 'forced';   Prompt = 'Responde solo HOLA.';                                      Deny = $false; Retry = $false; Seconds = 10; ForceClose = $true }
)

$all = @()
$happyLines = @()
for ($i = 0; $i -lt $scenarios.Count; $i++) {
    $s = $scenarios[$i]
    Write-Host "capturing $($s.Name)..."
    $lines = Capture-Scenario -Name $s.Name -Prompt $s.Prompt -Base ([uint64]($i * 200000)) -Deny $s.Deny -Retry $s.Retry -Seconds $s.Seconds -ForceClose:$s.ForceClose
    $all += $lines
    if ($s.Name -eq 'happy') { $happyLines = $lines }
}

Invoke-HarpeQuiet @('server', 'shutdown', '--pipe', $pipe)
if (-not $daemon.HasExited) { Stop-Process -Id $daemon.Id -Force -ErrorAction SilentlyContinue }

$ordered = $all | Sort-Object -Property T, Seq
$out = Join-Path $FixtureDir 'held_out_v2.jsonl'
Write-TextNoBom -Path $out -Text (($ordered | ForEach-Object { $_.Json }) -join "`n")

$heuristicLines = $happyLines | Where-Object { $_.Json -match '"type":"(start|output|resize|end)"' } | Sort-Object -Property T, Seq
$heuristicOut = Join-Path $FixtureDir 'held_out_v2_heuristics.jsonl'
Write-TextNoBom -Path $heuristicOut -Text (($heuristicLines | ForEach-Object { $_.Json }) -join "`n")

$states = @($ordered | Where-Object { $_.Json -match '"type":"ground_truth"' } | ForEach-Object { ($_.Json | ConvertFrom-Json).state })
Write-Host "fixture: $out"
Write-Host "lines: $($ordered.Count) | ground truth: $($states.Count)"
Write-Host "states: $($states -join ', ')"
Write-Host "heuristic fixture: $heuristicOut ($($heuristicLines.Count) lines)"

# The script is a check, not only a recorder: verify the criterion here too.
$report = & cargo run -q -p harpe-detector -- run $out --tolerance-ms 5000 2>&1 | Out-String
Write-Host $report
$match = [regex]::Match($report, 'accuracy:\s*([0-9.]+)%')
if (-not $match.Success) {
    throw "harpe-detector did not report accuracy"
}
$accuracy = [double]::Parse($match.Groups[1].Value, [System.Globalization.CultureInfo]::InvariantCulture)
if ($accuracy -lt 95.0) {
    throw "held-out accuracy $accuracy% is below 95%"
}
foreach ($required in @('WaitingPermission', 'Error', 'Retrying', 'Closed')) {
    if ($states -notcontains $required) {
        throw "held-out capture is missing the $required state"
    }
}
Write-Host "HELD-OUT OK: $accuracy%"
if (-not $KeepTemp) {
    # Keep the capture directory: it is the audit trail for this run.
    Write-Host "capture trail: $root"
}
