param(
    [switch]$Rebuild
)

# Non-interactive end-to-end check for the read-only delegation trace. All
# state stays under target/. No daemon, panel, model, commit, push or global
# config is involved. Patterns are ASCII on purpose: Windows PowerShell 5.1
# may read a UTF-8 script without BOM as ANSI.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$work = Join-Path $TargetDir "delegate-trace-check-$suffix"
$repo = Join-Path $work 'repo'
$dir = Join-Path $work 'harpe'
$auditPath = Join-Path $dir 'delegations.jsonl'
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
            Code  = $LASTEXITCODE
            Text  = [System.IO.File]::ReadAllText($stdout)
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

function Files {
    return @(Get-ChildItem -Path $work -Recurse -File | ForEach-Object { $_.FullName } | Sort-Object) -join '|'
}

try {
    New-Item -ItemType Directory -Force -Path $repo, $dir | Out-Null
    Invoke-Git @('init', '-q') | Out-Null
    Invoke-Git @('config', 'user.email', 'harpe@example.test') | Out-Null
    Invoke-Git @('config', 'user.name', 'Harpe Test') | Out-Null
    [System.IO.File]::WriteAllText((Join-Path $repo 'README.md'), "semilla`n")
    Invoke-Git @('add', 'README.md') | Out-Null
    Invoke-Git @('commit', '-q', '-m', 'seed') | Out-Null
    Write-Host "delegation trace check on $dir"

    $help = Invoke-Harpe @('delegate', 'trace', '--help')
    Check ($help.Code -eq 0 -and $help.Text -match '--worktree') 'trace help exposes the worktree filter'
    Check ($help.Text -match '--candidate' -and $help.Text -match '--text') 'trace help exposes hash filter and text mode'

    $empty = Delegate @('trace')
    $quiet = $empty.Text | ConvertFrom-Json
    Check ($empty.Code -eq 0 -and $quiet.schema -eq 'harpe-delegate-trace/v1') 'an absent audit has its own schema'
    Check ($quiet.lines -eq 0 -and $quiet.events.Count -eq 0) 'an absent audit is an empty timeline'
    Check (-not (Test-Path $auditPath)) 'tracing never creates the audit file'

    $task = & $harpe tasks --dir (Join-Path $dir 'tasks') plan `
        --title 'Explorar parser' --understanding unclear --risk low `
        --spec 'Hay que recorrer el parser antes de tocarlo.' | ConvertFrom-Json
    Check ($LASTEXITCODE -eq 0 -and $task.id) 'an unclear task can be created'

    $applied = Delegate @('apply', '--task', $task.id, '--approve')
    Check ($applied.Code -eq 0) 'an approved apply creates the worktree'
    $delegated = $applied.Text | ConvertFrom-Json
    $short = $delegated.candidate.Substring(0, 8)

    $saved = Delegate @('outcome', '--worktree', $delegated.worktree, '--verdict', 'valio', '--note', 'encontro la causa')
    Check ($saved.Code -eq 0) 'a human verdict can be recorded'

    $launch = @{
        schema    = 'harpe-delegate/v1'
        action    = 'launch'
        candidate = $delegated.candidate
        worktree  = $delegated.worktree
        reason    = 'explorar'
        panels    = 1
    } | ConvertTo-Json -Compress
    Add-Content -Path $auditPath -Value $launch
    Add-Content -Path $auditPath -Value 'no es json'
    Add-Content -Path $auditPath -Value '{"action":"desconocida"}'
    $noise = @{
        action    = 'apply'
        date      = 'CLAVE_SECRETA=123'
        reason    = 'CONTRASENA=abc'
        candidate = 'zz-no-hash'
        worktree  = 'C:/temp/CLAVE_SECRETA/wt'
        note      = 'API_KEY=abcdef123456'
        token     = 'TOKEN_SECRETO=xyz'
    } | ConvertTo-Json -Compress
    Add-Content -Path $auditPath -Value $noise

    $report = Delegate @('trace')
    $trace = $report.Text | ConvertFrom-Json
    Check ($report.Code -eq 0) 'the trace report is read-only and exits cleanly'
    Check ($trace.lines -eq 6) 'every audit line is counted'
    Check ($trace.unreadable -eq 2) 'malformed and undeclared actions are counted, not copied'
    Check ($trace.events.Count -eq 4) 'only declared actions become events'
    Check ($trace.events[3].panel -eq 'wt' -and $trace.events[3].candidate -eq 'no legible') 'a hand-written line is screened, not followed'
    Check ($trace.events[0].action -eq 'aplicar') 'apply is shown as aplicar'
    Check ($trace.events[1].action -eq 'resultado') 'outcome is shown as resultado'
    Check ($trace.events[2].action -eq 'lanzar' -and $trace.events[2].panels -eq 1) 'a daemon launch is shown as a panel'
    Check ($trace.events[0].candidate -eq $short) 'the frozen hash is abbreviated'
    Check ($trace.events[0].reason -eq 'explorar') 'the declared motive is preserved'
    Check ($trace.text -match 'datos, no' -and $trace.text -match 'no ejecuta nada') 'the text marks data and refuses execution'
    Check ($trace.text.Contains($short) -and $trace.text.Length -le 4000) 'the text is bounded and useful'
    Check (-not $report.Text.Contains('CLAVE_SECRETA') -and -not $report.Text.Contains('API_KEY')) 'secrets in hand-written lines never reach stdout'
    Check (-not $report.Text.Contains('TOKEN_SECRETO') -and -not $report.Text.Contains('zz-no-hash')) 'tokens and invalid hashes never reach stdout'

    $byWorktree = (Delegate @('trace', '--worktree', $delegated.worktree)).Text | ConvertFrom-Json
    Check ($byWorktree.events.Count -eq 3) 'the worktree filter matches case-insensitively'
    $byHash = (Delegate @('trace', '--candidate', $short.ToUpperInvariant())).Text | ConvertFrom-Json
    Check ($byHash.events.Count -eq 3) 'the hash filter accepts an uppercase prefix'
    $noMatch = (Delegate @('trace', '--candidate', 'zzzz')).Text | ConvertFrom-Json
    Check ($noMatch.events.Count -eq 0 -and $noMatch.lines -eq 6) 'a filter without matches is quiet'

    $text = (Delegate @('trace', '--text')).Text
    Check ($text.StartsWith('--- harpe-delegate-trace/v1')) 'text mode prints only the paste-ready block'
    Check (-not $text.Contains('"schema"') -and $text -match 'Traza:') 'text mode hides the JSON wrapper'
    Check ($text.Length -le 4000 -and -not $text.Contains('API_KEY')) 'text mode stays bounded and clean'

    $before = Files
    Delegate @('trace') | Out-Null
    Check ($before -eq (Files)) 'deriving the trace never writes files'

    foreach ($name in @('outcome', 'value', 'trace')) {
        $subHelp = Invoke-Harpe @('delegate', $name, '--help')
        Check ($subHelp.Code -eq 0) "harpe delegate $name --help"
    }
} finally {
    if (Test-Path $work) { Remove-Item -Path $work -Recurse -Force }
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'DELEGATION TRACE CHECK OK'
exit 0
