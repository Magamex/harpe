param([switch]$Rebuild)

# Checks for the benchmark harness itself. It uses a synthetic task so the
# instrumentation is verified without depending on the real task results.
. (Join-Path $PSScriptRoot '..\scripts\lib.ps1')

$script:failures = 0
function Check {
    param([bool]$Ok, [string]$Label)
    if ($Ok) { Write-Host "  OK  $Label" } else { Write-Host "FAIL  $Label"; $script:failures++ }
}

function Utf8 {
    return New-Object System.Text.UTF8Encoding($false)
}

$runner = Join-Path $PSScriptRoot 'run.ps1'
$tasks = Join-Path $PSScriptRoot 'tasks.ps1'
$accept = Join-Path $PSScriptRoot 'accept.ps1'

Check (Test-Path $runner) 'benchmark runner exists'
Check (Test-Path $tasks) 'real task set exists'
Check (Test-Path $accept) 'separate acceptance file exists'

if ($script:failures -gt 0) { exit 1 }

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$root = Join-Path $TargetDir ('bench-check-' + [guid]::NewGuid().ToString('N'))
$fakeTasks = Join-Path $root 'tasks.fake.ps1'
$fakeAccept = Join-Path $root 'accept.fake.ps1'
$result = Join-Path $root 'results.json'
New-Item -ItemType Directory -Force -Path $root | Out-Null

# The executor is deliberately not told about the acceptance file.
$tasksBody = @'
$Tasks = @(
    @{
        Id = 'synthetic'
        Title = 'Synthetic instrumentation check'
        Why = 'Checks the harness, not the flow'
        Setup = { Write-Utf8 (Join-Path $Work 'context/seed.txt') 'seed' }
        Manual = { Step-Invoke { Write-Utf8 (Join-Path $Work 'context/handoff.md') 'manual' } }
        Flow = { Step-Invoke { Write-Utf8 (Join-Path $Work 'context/handoff.md') ('flow' + ('x' * $script:BenchRound)) } }
    }
)
'@
$acceptBody = @'
$Acceptance = @{
    synthetic = {
        param([string]$Work)
        $path = Join-Path $Work 'context/handoff.md'
        return (Test-Path $path) -and ((Get-Content $path -Raw) -match 'flow')
    }
}
'@
[System.IO.File]::WriteAllText($fakeTasks, $tasksBody, (Utf8))
[System.IO.File]::WriteAllText($fakeAccept, $acceptBody, (Utf8))

try {
    & $runner -Rounds 2 -Harpe $harpe -TasksFile $fakeTasks -AcceptanceFile $fakeAccept -OutFile $result
    $runnerExit = $LASTEXITCODE
    Check ($runnerExit -eq 0) 'runner exits cleanly when flow acceptance passes'
    Check (Test-Path $result) 'runner writes a JSON result'

    if (Test-Path $result) {
        $data = [System.IO.File]::ReadAllText($result, (Utf8)) | ConvertFrom-Json
        $rounds = @($data.rounds)
        $summaries = @($data.summary)
        $manual = $summaries | Where-Object { $_.arm -eq 'manual' }
        $flow = $summaries | Where-Object { $_.arm -eq 'flow' }

        Check ($data.schema -eq 'harpe-local-bench/v1') 'result has a versioned schema'
        Check ($rounds.Count -eq 4) 'runner records every task, arm and round'
        Check (@($rounds | Where-Object { $_.work -notlike "$TargetDir*" }).Count -eq 0) 'all work stays under target/'
        Check (@($rounds | Where-Object { $_.ms -le 0 }).Count -eq 0) 'elapsed time is measured'
        Check ($manual.acceptance_passed -eq 0 -and $flow.acceptance_passed -eq 2) 'acceptance is evaluated per arm'
        Check ($manual.median_context_bytes -eq 6 -and $flow.median_context_bytes -eq 5.5) 'context bytes are measured from artifacts'
        Check ($flow.variance_context_bytes -eq 0.25) 'variance is published'
        Check ($manual.median_steps -eq 1 -and $flow.median_steps -eq 1) 'steps are counted by Step-Invoke'
    }

    $tasksRaw = [System.IO.File]::ReadAllText($tasks, (Utf8))
    $acceptRaw = [System.IO.File]::ReadAllText($accept, (Utf8))
    $ids = @('memory-resume', 'task-handoff', 'receipt-freeze', 'safe-install')

    foreach ($id in $ids) {
        Check ($tasksRaw.Contains("Id    = '$id'")) "real executor defines $id"
        Check ($acceptRaw.Contains("'$id' =")) "separate acceptance defines $id"
    }

    $armCount = ([regex]::Matches($tasksRaw, 'Manual = \{')).Count
    $flowCount = ([regex]::Matches($tasksRaw, 'Flow = \{')).Count
    Check ($armCount -eq 4 -and $flowCount -eq 4) 'every real task has both arms'
    Check ($tasksRaw -cnotmatch 'accept\.ps1|Acceptance') 'executor cannot see acceptance criteria'
    Check ($acceptRaw -notmatch '\$Harpe|Start-Process|Set-Content|Write-Utf8|Add-Content') 'acceptance is read-only'
} finally {
    if (Test-Path $root) { Remove-Item -Path $root -Recurse -Force }
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'BENCH CHECK OK'
exit 0
