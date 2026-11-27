param(
    [int]$Rounds = 7,
    [switch]$Rebuild,
    [string]$Harpe,
    [string]$TasksFile = (Join-Path $PSScriptRoot 'tasks.ps1'),
    [string]$AcceptanceFile = (Join-Path $PSScriptRoot 'accept.ps1'),
    [string]$OutFile = [System.IO.Path]::GetFullPath((Join-Path (Join-Path $PSScriptRoot '..') 'target/bench/results.json'))
)

# Local, reproducible benchmark of Harpe's own flow. Each task is executed in
# an isolated directory under target/, once without the flow and once with it.
# Acceptance criteria are loaded only after every execution has finished, so
# the executor cannot shape its output around them. No model calls are made.
. (Join-Path $PSScriptRoot '..\scripts\lib.ps1')

function Utf8 {
    return New-Object System.Text.UTF8Encoding($false)
}

function Write-Utf8 {
    param([string]$Path, [string]$Text)
    $parent = Split-Path -Parent $Path
    if ($parent -and -not (Test-Path $parent)) { New-Item -ItemType Directory -Force -Path $parent | Out-Null }
    [System.IO.File]::WriteAllText($Path, $Text, (Utf8))
}

function Step-Invoke {
    param([scriptblock]$Body)
    $script:BenchSteps++
    & $Body
}

function Get-ContextBytes {
    param([string]$Path)
    $handoff = Join-Path $Path 'context/handoff.md'
    if (-not (Test-Path $handoff)) { return [long]0 }
    return [long](Get-Item $handoff).Length
}

function Get-Stats {
    param([double[]]$Values)

    $sorted = @($Values | Sort-Object)
    $count = $sorted.Count
    if ($count -eq 0) {
        return [pscustomobject]@{ Median = [double]0; Variance = [double]0; Min = [double]0; Max = [double]0 }
    }
    $middle = [int][math]::Floor($count / 2)
    if ($count % 2 -eq 1) {
        $median = [double]$sorted[$middle]
    } else {
        $median = ([double]$sorted[$middle - 1] + [double]$sorted[$middle]) / 2
    }
    $sum = [double]0
    foreach ($value in $sorted) {
        $delta = [double]$value - $median
        $sum += $delta * $delta
    }
    return [pscustomobject]@{
        Median   = $median
        Variance = $sum / $count
        Min      = [double]$sorted[0]
        Max      = [double]$sorted[$count - 1]
    }
}

if (-not $Harpe) { $Harpe = Get-Binary 'harpe' -Rebuild:$Rebuild }
if (-not (Test-Path $TasksFile)) { throw "no tasks file: $TasksFile" }
if (-not (Test-Path $AcceptanceFile)) { throw "no acceptance file: $AcceptanceFile" }

$root = Join-Path $TargetDir ('bench-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $root | Out-Null
$outParent = Split-Path -Parent $OutFile
if ($outParent -and -not (Test-Path $outParent)) { New-Item -ItemType Directory -Force -Path $outParent | Out-Null }

# The executor sees $Harpe, $Work, $BenchRound, Step-Invoke and Write-Utf8.
# It is never given $AcceptanceFile or the acceptance predicates.
$script:Tasks = @()
. $TasksFile
$Tasks = @($script:Tasks)

$records = @()
foreach ($task in $Tasks) {
    foreach ($arm in @('manual', 'flow')) {
        for ($round = 1; $round -le $Rounds; $round++) {
            $work = Join-Path $root ($task.Id + '-' + $arm + '-' + $round)
            New-Item -ItemType Directory -Force -Path (Join-Path $work 'context') | Out-Null
            $script:BenchSteps = 0
            $script:BenchRound = $round
            $Work = $work
            $watch = [System.Diagnostics.Stopwatch]::StartNew()
            Push-Location $work
            try {
                & $task.Setup
                if ($arm -eq 'manual') { & $task.Manual } else { & $task.Flow }
            } finally {
                Pop-Location
                $watch.Stop()
            }
            $records += [pscustomobject]@{
                task           = $task.Id
                arm            = $arm
                round          = $round
                steps          = [int]$script:BenchSteps
                ms             = [math]::Round($watch.Elapsed.TotalMilliseconds, 3)
                context_bytes  = [long](Get-ContextBytes $work)
                work           = $work
                acceptance     = $false
            }
        }
    }
}

# Loaded only now: no executor has run with the predicates in scope.
$script:Acceptance = @{}
. $AcceptanceFile
foreach ($entry in $records) {
    if ($script:Acceptance.ContainsKey($entry.task)) {
        $entry.acceptance = [bool](& $script:Acceptance[$entry.task] $entry.work)
    }
}

$summary = @()
foreach ($task in $Tasks) {
    foreach ($arm in @('manual', 'flow')) {
        $subset = @($records | Where-Object { $_.task -eq $task.Id -and $_.arm -eq $arm })
        $time = Get-Stats @($subset | ForEach-Object { [double]$_.ms })
        $steps = Get-Stats @($subset | ForEach-Object { [double]$_.steps })
        $bytes = Get-Stats @($subset | ForEach-Object { [double]$_.context_bytes })
        $passed = @($subset | Where-Object { $_.acceptance }).Count
        $summary += [pscustomobject]@{
            task                    = $task.Id
            arm                     = $arm
            rounds                  = $subset.Count
            acceptance_passed       = $passed
            acceptance_rate         = [math]::Round($passed / $subset.Count, 3)
            median_ms               = $time.Median
            variance_ms             = $time.Variance
            median_steps            = $steps.Median
            variance_steps          = $steps.Variance
            median_context_bytes    = $bytes.Median
            variance_context_bytes  = $bytes.Variance
        }
    }
}

$payload = [ordered]@{
    schema              = 'harpe-local-bench/v1'
    generated           = [DateTime]::UtcNow.ToString('o')
    binary              = $Harpe
    rounds_per_arm      = $Rounds
    metric_definitions  = [ordered]@{
        context_bytes = 'UTF-8 bytes of <work>/context/handoff.md; the artifact handed to an agent'
        steps         = 'counted by Step-Invoke in the executor'
        ms            = 'wall clock around setup plus one arm, per round'
        variance      = 'population variance around the median, across rounds'
        acceptance    = 'read-only predicates from accept.ps1, loaded after all executions'
    }
    summary             = @($summary)
    rounds              = @($records)
}
[System.IO.File]::WriteAllText($OutFile, ($payload | ConvertTo-Json -Depth 8), (Utf8))

$summary | Format-Table task, arm, rounds, acceptance_passed, median_ms, variance_ms, median_steps, median_context_bytes, variance_context_bytes -AutoSize | Out-String | Write-Host
Write-Host "results: $OutFile"

$failed = @($records | Where-Object { $_.arm -eq 'flow' -and -not $_.acceptance })
if ($failed.Count -gt 0) {
    Write-Host "FAIL flow acceptance: $($failed.Count) round(s)"
    exit 1
}
Write-Host 'BENCH OK'
exit 0
