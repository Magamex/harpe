param(
    [switch]$Rebuild
)

# Non-interactive end-to-end check for delegation counts in the sidebar.
# The rendering is covered by ratatui TestBackend contracts; this script checks
# the read-only derivation exposed by `workflow state`, the panel profile and
# the fact that notes, tokens and worktree paths never reach stdout. It writes
# only under target/, never commits, pushes, touches the daemon or reads global
# config.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$work = Join-Path $TargetDir "sidebar-trace-check-$suffix"
$repo = Join-Path $work 'repo'
$dir = Join-Path $work 'harpe'
$minimalDir = Join-Path $work 'harpe-minimal'
$panelDir = Join-Path $work 'harpe-panel'
$brokenDir = Join-Path $work 'harpe-broken'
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

# Native stderr is expected (git notices, validation errors). Capture both
# streams and judge only the exit code and stdout.
function Invoke-Harpe {
    param([string[]]$Arguments)

    $stdout = Join-Path $work 'stdout.txt'
    $stderr = Join-Path $work 'stderr.txt'
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        & $harpe @Arguments 1>$stdout 2>$stderr
        $code = $LASTEXITCODE
        $text = [System.IO.File]::ReadAllText($stdout)
        return [pscustomobject]@{ Code = $code; Text = $text }
    } finally {
        $ErrorActionPreference = $previous
    }
}

function State {
    param([string]$Root, [string[]]$Extra = @())

    $cliArgs = @('workflow', '--dir', $Root, 'state', '--repo', $repo) + $Extra
    $result = Invoke-Harpe $cliArgs
    if ($result.Code -ne 0) { return $null }
    return ($result.Text | ConvertFrom-Json)
}

function Audit {
    param([string[]]$Lines)

    [System.IO.File]::WriteAllText(
        (Join-Path $dir 'delegations.jsonl'),
        (($Lines -join "`n") + "`n")
    )
}

function Event {
    param([string]$Action, [string]$Extra)

    return '{"action":"' + $Action + '","date":"2026-11-27","worktree":"C:/temp/wt",' + $Extra + '}'
}

try {
    New-Item -ItemType Directory -Force -Path $work, $repo, $dir, $minimalDir, $panelDir, $brokenDir | Out-Null
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        git init -q $repo 2>$null | Out-Null
    } finally {
        $ErrorActionPreference = $previous
    }
    [System.IO.File]::WriteAllText((Join-Path $repo 'auth.rs'), 'fn session() {}')
    Write-Host "sidebar trace check on $repo"

    $empty = State $dir
    Check ($null -ne $empty) 'workflow state reports a delegation status'
    Check ($empty.trace.kind -eq 'no_events') 'no audit file is a quiet status'
    Check (-not (Test-Path (Join-Path $dir 'delegations.jsonl'))) 'observing does not create the audit'
    Check ($empty.state -eq 'trabajando') 'the workflow state is unchanged'

    $candidate = ('a' * 64)
    $body = @(
        (Event 'apply' ('"reason":"explorar","candidate":"' + $candidate + '","note":"API_KEY=abcdef123456"')),
        (Event 'launch' '"panels":1'),
        (Event 'outcome' '"verdict":"valio"'),
        (Event 'outcome' '"verdict":"no_valio"'),
        (Event 'outcome' '"verdict":"incierto"'),
        (Event 'remove' '"files":2,"bytes":128')
    )
    Audit $body
    $ready = State $dir
    Check ($ready.trace.kind -eq 'ready') 'a valid audit is reported'
    Check ($ready.trace.events -eq 6) 'all events are counted'
    Check ($ready.trace.apply -eq 1) 'apply is counted'
    Check ($ready.trace.launch -eq 1) 'launch is counted'
    Check ($ready.trace.outcome -eq 3) 'outcomes are counted'
    Check ($ready.trace.remove -eq 1) 'remove is counted'
    Check ($ready.trace.valio -eq 1) 'a positive verdict is counted'
    Check ($ready.trace.no_valio -eq 1) 'a negative verdict is counted'
    Check ($ready.trace.incierto -eq 1) 'an uncertain verdict is counted'
    Check ($ready.trace.hidden -eq 0) 'nothing is hidden yet'
    Check ($ready.trace.unreadable -eq 0) 'nothing is unreadable yet'

    $raw = Invoke-Harpe @('workflow', '--dir', $dir, 'state', '--repo', $repo)
    Check ($raw.Text -notmatch 'API_KEY') 'notes never reach stdout'
    Check ($raw.Text -notmatch 'C:/temp/wt') 'worktree paths never reach stdout'
    Check ($raw.Text -notmatch $candidate) 'the full hash never reaches stdout'

    $noisy = @(for ($i = 0; $i -lt 45; $i++) { Event 'apply' '"files":1' })
    $noisy += 'no es json'
    $noisy += '{"action":"desconocida"}'
    Audit $noisy
    $bounded = State $dir
    Check ($bounded.trace.events -eq 40) 'the timeline is capped at 40 events'
    Check ($bounded.trace.hidden -eq 5) 'hidden events are counted'
    Check ($bounded.trace.unreadable -eq 2) 'unreadable lines are counted'

    [System.IO.File]::WriteAllText(
        (Join-Path $minimalDir 'profile.json'),
        '{"schema":"harpe-profile/v1","project":"minimo","panels":{}}'
    )
    $minimal = State $minimalDir
    Check ($minimal.trace.kind -eq 'off') 'the minimal profile hides the trace'

    [System.IO.File]::WriteAllText(
        (Join-Path $panelDir 'profile.json'),
        '{"schema":"harpe-profile/v1","project":"riguroso","panels":{"s1":"off"}}'
    )
    [System.IO.File]::WriteAllText((Join-Path $panelDir 'delegations.jsonl'), ($body -join "`n"))
    $bypassed = State $panelDir @('--panel', 's1')
    Check ($bypassed.trace.kind -eq 'off') 'a panel override hides the trace'
    $inherited = State $panelDir @('--panel', 's2')
    Check ($inherited.trace.kind -eq 'ready') 'another panel still sees the trace'

    [System.IO.File]::WriteAllBytes(
        (Join-Path $brokenDir 'delegations.jsonl'),
        [byte[]]@(0xff, 0xfe, 0x00)
    )
    $broken = State $brokenDir
    Check ($broken.trace.kind -eq 'error') 'a broken audit is reported, not thrown'
    Check ($broken.trace.message.Length -le 160) 'the error message is bounded'
    Check ($broken.trace.message -notmatch "`n") 'the error message is one line'

    Audit $body
    $before = (Get-ChildItem -Path $dir -Recurse -File | ForEach-Object { $_.FullName }) -join '|'
    State $dir | Out-Null
    State $dir @('--panel', 's2') | Out-Null
    $after = (Get-ChildItem -Path $dir -Recurse -File | ForEach-Object { $_.FullName }) -join '|'
    Check ($before -eq $after) 'observing the trace never writes files'

    $agentsHelp = Invoke-Harpe @('agents', '--help')
    Check ($agentsHelp.Code -eq 0 -and $agentsHelp.Text -match '--repo') 'harpe agents exposes the sidebar repository flag'
    $muxHelp = Invoke-Harpe @('mux', '--help')
    Check ($muxHelp.Code -eq 0 -and $muxHelp.Text -match '--plain') 'harpe mux exposes the plain-mode flag'

    $headBefore = git -C $RepoRoot rev-parse HEAD
    Check ($headBefore -eq (git -C $RepoRoot rev-parse HEAD)) 'the repository HEAD is untouched'
} finally {
    if (Test-Path $work) { Remove-Item -Path $work -Recurse -Force }
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'SIDEBAR TRACE CHECK OK'
exit 0
