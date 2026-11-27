param(
    [switch]$Rebuild
)

# Non-interactive end-to-end check for `harpe profile`. Everything stays under
# target/, so the real .harpe directory and the user's config are untouched.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$script:dir = Join-Path $TargetDir ("profile-check-" + [guid]::NewGuid().ToString('N'))
$script:outside = Join-Path $TargetDir ("profile-outside-" + [guid]::NewGuid().ToString('N'))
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

# Native stderr is expected (backup notices, validation errors). Windows
# PowerShell turns it into a terminating error under `Stop`, so capture both
# streams into files and judge only the exit code and stdout.
function Invoke-Harpe {
    param([string[]]$Arguments)

    $stdout = Join-Path $script:dir 'stdout.txt'
    $stderr = Join-Path $script:dir 'stderr.txt'
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        & $harpe @Arguments 1> $stdout 2> $stderr
        $script:harpeExit = $LASTEXITCODE
        $script:harpeOut = Get-Content -Path $stdout -Raw
    } finally {
        $ErrorActionPreference = $previous
    }
}

try {
    New-Item -ItemType Directory -Force -Path $script:dir | Out-Null
    Write-Host "profile check on $script:dir"

    Invoke-Harpe @('profile', '--dir', $script:dir, 'show')
    $shown = $script:harpeOut | ConvertFrom-Json
    Check ($script:harpeExit -eq 0 -and $shown.config.project -eq 'equilibrado') 'missing file defaults to equilibrado'
    Check ($shown.plan.enabled -and $shown.plan.guard) 'balanced plan keeps the guard'
    Check (@($shown.pieces).Count -eq 6) 'the six pieces are declared'
    Check (@($shown.pieces | Where-Object { $_.piece -eq 'guard' -and $_.enabled }).Count -eq 1) 'guard is on by default'
    Check (@($shown.pieces | Where-Object { $_.piece -eq 'review' -and $_.enabled }).Count -eq 1) 'review is on by default'
    Check ($shown.cost.files -eq 0) 'empty directories have zero cost'

    Invoke-Harpe @('profile', '--dir', $script:dir, 'set', 'minimo', '--repo', $RepoRoot)
    Check ($script:harpeExit -eq 0) 'set minimo writes the project profile'
    $file = Join-Path $script:dir 'profile.json'
    Check (Test-Path $file) 'profile lives in the project directory'
    $raw = Get-Content -Path $file -Raw
    Check ($raw -match '"schema": "harpe-profile/v1"') 'profile file carries a schema'
    Check ($raw -match '"project": "minimo"') 'profile file records the selected profile'

    Invoke-Harpe @('profile', '--dir', $script:dir, 'set', 'equilibrado', '--repo', $RepoRoot)
    Check ($script:harpeExit -eq 0 -and (Test-Path (Join-Path $script:dir 'profile.json.harpe-backup'))) 'overwrite keeps one backup'
    $backup = Get-Content -Path (Join-Path $script:dir 'profile.json.harpe-backup') -Raw
    Check ($backup -match '"project": "minimo"') 'backup holds the previous profile'

    Invoke-Harpe @('profile', '--dir', $script:dir, 'panel', 's1', 'off', '--repo', $RepoRoot)
    Check ($script:harpeExit -eq 0) 'panel bypass is accepted'
    Invoke-Harpe @('profile', '--dir', $script:dir, 'show', '--panel', 's1')
    $off = $script:harpeOut | ConvertFrom-Json
    Check (-not $off.plan.enabled -and -not $off.plan.resolved) 'panel off disables the flow'
    Check ($off.plan.guard -and $off.enabled_bytes -eq 0) 'panel off keeps the guard and reads no cost'
    Check (@($off.pieces | Where-Object { $_.enabled }).Count -eq 1) 'only the guard stays enabled'

    Invoke-Harpe @('profile', '--dir', $script:dir, 'panel', 's1', 'inherit', '--repo', $RepoRoot)
    $cleared = Get-Content -Path $file -Raw | ConvertFrom-Json
    Check (@($cleared.panels.PSObject.Properties).Count -eq 0) 'inherit clears the override'

    $utf8 = New-Object System.Text.UTF8Encoding($false)
    foreach ($entry in @(
        @('memory/a.md', 'memory text'),
        @('memory/.gitkeep', ''),
        @('tasks/t.md', 'task text'),
        @('tasks/note.txt', 'ignored'),
        @('receipts/r.json', '{}'),
        @('receipts/ignored.md', 'ignored')
    )) {
        $path = Join-Path $script:dir $entry[0]
        New-Item -ItemType Directory -Force -Path (Split-Path $path -Parent) | Out-Null
        [System.IO.File]::WriteAllText($path, $entry[1], $utf8)
    }

    Invoke-Harpe @('profile', '--dir', $script:dir, 'cost')
    $cost = $script:harpeOut | ConvertFrom-Json
    Check ($script:harpeExit -eq 0 -and $cost.files -eq 3 -and $cost.bytes -eq 22) 'cost counts only flow artifacts'
    Check (@($cost.lines | Where-Object { $_.piece -eq 'memory' -and $_.bytes -eq 11 }).Count -eq 1) 'memory bytes are reported'
    Check (@($cost.lines | Where-Object { $_.piece -eq 'receipts' -and $_.bytes -eq 2 }).Count -eq 1) 'receipt bytes are reported'

    Invoke-Harpe @('profile', '--dir', $script:dir, 'show')
    $balanced = $script:harpeOut | ConvertFrom-Json
    Check ($balanced.enabled_bytes -eq 22) 'balanced profile reads the flow cost'

    Invoke-Harpe @('profile', '--dir', $script:dir, 'set', 'minimo', '--repo', $RepoRoot)
    Invoke-Harpe @('profile', '--dir', $script:dir, 'show')
    $minimal = $script:harpeOut | ConvertFrom-Json
    Check ($minimal.enabled_bytes -eq 0) 'minimal profile reads no flow cost'

    Invoke-Harpe @('profile', '--dir', $script:dir, 'set', 'equilibrado', '--repo', $RepoRoot)
    Invoke-Harpe @('profile', '--dir', $script:dir, 'panel', 's2', 'off', '--repo', $RepoRoot)
    $taskDir = Join-Path $script:dir 'tasks'
    # The cost fixture used a deliberately tiny Markdown file; remove it before
    # asking the task store to parse real documents.
    Remove-Item -Path (Join-Path $taskDir 't.md') -Force
    Invoke-Harpe @('tasks', '--dir', $taskDir, 'plan', '--title', 'Decidir rollback',
        '--understanding', 'unclear', '--risk', 'high', '--resumable', 'false',
        '--spec', 'Hay que elegir entre dos caminos.') | Out-Null
    $task = $script:harpeOut | ConvertFrom-Json
    Invoke-Harpe @('tasks', '--dir', $taskDir, 'update', $task.id,
        '--pending', 'Decision: elegir el rollback') | Out-Null
    Check ($script:harpeExit -eq 0) 'the task records a decision request'

    Invoke-Harpe @('workflow', '--dir', $script:dir, 'state')
    $state = $script:harpeOut | ConvertFrom-Json
    Check ($script:harpeExit -eq 0 -and $state.state -like 'necesita*') 'balanced state follows file evidence'
    Check ($state.profile -eq 'equilibrado') 'workflow state names the profile'

    Invoke-Harpe @('workflow', '--dir', $script:dir, 'state', '--panel', 's2')
    $bypassed = $script:harpeOut | ConvertFrom-Json
    Check ($bypassed.profile -eq 'off' -and $bypassed.state -eq 'trabajando') 'panel off ignores file evidence'
    Check (-not $bypassed.open_tasks -and -not $bypassed.decision_pending) 'panel off reports no file evidence'

    [System.IO.File]::WriteAllText($file, '{"schema":"other/v1","project":"minimo"}', $utf8)
    Invoke-Harpe @('profile', '--dir', $script:dir, 'show')
    Check ($script:harpeExit -ne 0) 'an unknown schema is rejected'

    [System.IO.File]::WriteAllText($file, '{"schema":"harpe-profile/v1","project":"rapido"}', $utf8)
    Invoke-Harpe @('profile', '--dir', $script:dir, 'show')
    Check ($script:harpeExit -ne 0) 'an unknown profile is rejected'

    New-Item -ItemType Directory -Force -Path $script:outside | Out-Null
    Invoke-Harpe @('profile', '--dir', $script:outside, 'set', 'minimo', '--repo', $script:dir)
    Check ($script:harpeExit -ne 0 -and -not (Test-Path (Join-Path $script:outside 'profile.json'))) 'the path guardrail refuses writes outside the repo'

    Invoke-Harpe @('profile', '--help')
    Check ($script:harpeExit -eq 0) 'harpe profile --help'
} finally {
    if (Test-Path $script:dir) { Remove-Item -Path $script:dir -Recurse -Force }
    if (Test-Path $script:outside) { Remove-Item -Path $script:outside -Recurse -Force }
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'PROFILE CHECK OK'
exit 0
