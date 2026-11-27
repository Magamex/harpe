param(
    [switch]$Rebuild
)

# Non-interactive end-to-end check for the local delegation verdict. Everything
# stays under target/: a throwaway git repo and a private harness directory. No
# daemon, panel, model, commit, push or global config is involved.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$work = Join-Path $TargetDir "delegation-value-check-$suffix"
$repo = Join-Path $work 'repo'
$dir = Join-Path $work 'harpe'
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

function Invoke-Harpe {
    param([string[]]$Arguments)

    $stdout = Join-Path $work 'stdout.txt'
    $stderr = Join-Path $work 'stderr.txt'
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        & $harpe @Arguments 1>$stdout 2>$stderr
        return [pscustomobject]@{
            Code = $LASTEXITCODE
            Text = [System.IO.File]::ReadAllText($stdout)
            Error = [System.IO.File]::ReadAllText($stderr)
        }
    } finally {
        $ErrorActionPreference = $previous
    }
}

function Invoke-Git {
    param([string[]]$Arguments)

    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $text = & git -C $repo @Arguments 2>&1 | Out-String
        return [pscustomobject]@{ Code = $LASTEXITCODE; Text = $text }
    } finally {
        $ErrorActionPreference = $previous
    }
}

function Delegate {
    param([string[]]$Arguments)
    return Invoke-Harpe (@('delegate', '--repo', $repo, '--dir', $dir) + $Arguments)
}

try {
    New-Item -ItemType Directory -Force -Path $repo, $dir | Out-Null
    Invoke-Git @('init', '-q') | Out-Null
    Invoke-Git @('config', 'user.email', 'harpe@example.test') | Out-Null
    Invoke-Git @('config', 'user.name', 'Harpe Test') | Out-Null
    [System.IO.File]::WriteAllText((Join-Path $repo 'README.md'), "semilla`n")
    Invoke-Git @('add', 'README.md') | Out-Null
    Invoke-Git @('commit', '-q', '-m', 'seed') | Out-Null

    $task = & $harpe tasks --dir (Join-Path $dir 'tasks') plan `
        --title 'Explorar parser' --understanding unclear --risk low `
        --spec 'Hay que recorrer el parser antes de tocarlo.' | ConvertFrom-Json
    Check ($LASTEXITCODE -eq 0 -and $task.id) 'an unclear task can be created'

    $before = @(Get-ChildItem -Path $work -Directory -Filter 'repo-harpe-*').Count
    $applied = Delegate @('apply', '--task', $task.id, '--approve')
    $result = $applied.Text | ConvertFrom-Json
    Check ($applied.Code -eq 0) 'an approved apply creates the worktree'
    $auditPath = Join-Path $dir 'delegations.jsonl'
    $audit = [System.IO.File]::ReadAllText($auditPath)
    Check ($audit -match '"action":"apply"') 'the apply is audited locally'
    Check ($audit -match '"files":0') 'the audited cost counts files'
    Check ($audit -match '"bytes":0') 'the audited cost counts bytes'

    $bad = Delegate @('outcome', '--worktree', $result.worktree, '--verdict', 'quizá', '--note', 'CLAVE_SECRETA=abcdef123456')
    Check ($bad.Code -ne 0 -and $bad.Error -match 'resultado') 'an unknown verdict is refused'
    Check (-not $bad.Error.Contains('CLAVE_SECRETA')) 'the note is never echoed on error'

    $secret = Delegate @('outcome', '--worktree', $result.worktree, '--verdict', 'valio', '--note', 'API_KEY=abcdef123456')
    Check ($secret.Code -ne 0 -and $secret.Error -match 'secreto') 'a likely secret is refused in the note'

    $saved = Delegate @('outcome', '--worktree', $result.worktree, '--verdict', 'valio', '--note', 'encontro la causa del fallo')
    $outcome = $saved.Text | ConvertFrom-Json
    Check ($saved.Code -eq 0) 'a human verdict can be recorded'
    Check ($outcome.verdict -eq 'valio' -and $outcome.note -eq 'encontro la causa del fallo') 'the verdict and note are stored verbatim'
    Check ($outcome.candidate -eq $result.candidate) 'the verdict is keyed by the frozen candidate'

    $duplicate = Delegate @('outcome', '--worktree', $result.worktree, '--verdict', 'valio', '--note', 'intento de sobrescribir')
    Check ($duplicate.Code -ne 0 -and $duplicate.Error -match 'ya hay') 'an existing verdict is never overwritten'
    $lines = @(Get-Content -Path $auditPath)
    Check ($lines.Count -eq 2) 'the audit is append-only'
    Check (-not ([System.IO.File]::ReadAllText($auditPath)).Contains('token')) 'no token appears in the audit'

    $report = Delegate @('value')
    $value = $report.Text | ConvertFrom-Json
    Check ($report.Code -eq 0) 'the value report is read-only and exits cleanly'
    Check ($value.schema -eq 'harpe-delegate-value/v1') 'the report carries its own schema'
    Check ($value.delegations -eq 1 -and $value.measured -eq 1 -and $value.pending -eq 0) 'a measured delegation is not pending'
    Check ($value.valio -eq 1 -and $value.ratio -eq 1) 'the value ratio is visible'
    Check ($value.by_reason.Count -eq 1 -and $value.by_reason[0].reason -eq 'explorar') 'the report groups by the named reason'

    $secondTask = & $harpe tasks --dir (Join-Path $dir 'tasks') plan `
        --title 'Segunda exploración' --understanding unclear --risk low `
        --spec 'Otro recorrido independiente.' | ConvertFrom-Json
    $secondWorktree = Join-Path $work 'repo-harpe-segundo'
    $second = Delegate @('apply', '--task', $secondTask.id, '--worktree', $secondWorktree, '--approve')
    Check ($second.Code -eq 0) 'a second delegation can be prepared'
    $pending = (Delegate @('value')).Text | ConvertFrom-Json
    Check ($pending.delegations -eq 2 -and $pending.pending -eq 1 -and $pending.measured -eq 1) 'unmeasured delegations stay pending'

    $launch = @{
        schema    = 'harpe-delegate/v1'
        action    = 'launch'
        candidate = $result.candidate
        worktree  = $result.worktree
        reason    = 'explorar'
        panels    = 1
    } | ConvertTo-Json -Compress
    Add-Content -Path $auditPath -Value $launch
    $withPanels = (Delegate @('value')).Text | ConvertFrom-Json
    Check ($withPanels.delegations -eq 2 -and $withPanels.panels -eq 1) 'a daemon launch is counted as a panel of the same delegation'
    Check ($withPanels.valio -eq 1 -and $withPanels.pending -eq 1) 'the verdict survives the launch line'

    foreach ($name in @('outcome', 'value')) {
        $subHelp = Invoke-Harpe @('delegate', $name, '--help')
        Check ($subHelp.Code -eq 0) "harpe delegate $name --help"
    }

    $after = @(Get-ChildItem -Path $work -Directory -Filter 'repo-harpe-*').Count
    Check ($after -eq $before + 2) 'the check leaves its two worktrees under target/'
} finally {
    if (Test-Path $work) { Remove-Item -Path $work -Recurse -Force }
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'DELEGATION VALUE CHECK OK'
exit 0
