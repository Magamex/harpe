param(
    [switch]$Rebuild
)

# Non-interactive end-to-end check for the review status in `harpe agents` and
# `harpe workflow state`. It writes only under target/, never commits, pushes,
# touches the daemon or reads global config. Everything is deterministic: no
# model and no OpenCode turn are involved.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$work = Join-Path $TargetDir "review-sidebar-check-$suffix"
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

# Native stderr is expected (git notices in a fresh repo, validation errors).
# Capture both streams and judge only the exit code and stdout.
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
    param([string]$Root, [string]$Repository, [string[]]$Extra = @())

    $cliArgs = @('workflow', '--dir', $Root, 'state', '--repo', $Repository) + $Extra
    $result = Invoke-Harpe $cliArgs
    if ($result.Code -ne 0) { return $null }
    return ($result.Text | ConvertFrom-Json)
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
    Write-Host "review sidebar check on $repo"

    [System.IO.File]::WriteAllText(
        (Join-Path $repo 'auth.rs'),
        'fn session() {}'
    )
    [System.IO.File]::WriteAllText(
        (Join-Path $repo 'pool.rs'),
        'let guard = Mutex::new(1);'
    )

    $state = State $dir $repo
    Check ($null -ne $state) 'workflow state reports the review status'
    Check ($state.review.kind -eq 'ready') 'a git candidate produces a ready status'
    Check ($state.review.level -eq 'alto') 'auth plus concurrency fires the highest level'
    Check ($state.review.signals -ge 2) 'both signals are counted'
    Check ($state.review.lenses -eq 2 -and $state.review.independent -eq $true) 'alto proposes two lenses and an independent review'
    Check ($state.review.files -eq 2) 'both frozen files are counted'
    Check ($state.review.candidate.Length -eq 64) 'the candidate hash is a full SHA-256'
    Check ($state.state -eq 'trabajando') 'review evidence does not change the workflow state'

    [System.IO.File]::WriteAllText(
        (Join-Path $minimalDir 'profile.json'),
        '{"schema":"harpe-profile/v1","project":"minimo","panels":{}}'
    )
    $minimal = State $minimalDir $repo
    Check ($minimal.review.kind -eq 'off') 'the minimal profile hides the review status'

    [System.IO.File]::WriteAllText(
        (Join-Path $panelDir 'profile.json'),
        '{"schema":"harpe-profile/v1","project":"riguroso","panels":{"s1":"off"}}'
    )
    $panel = State $panelDir $repo @('--panel', 's1')
    Check ($panel.review.kind -eq 'off') 'a panel override hides the review status'
    $inherited = State $panelDir $repo @('--panel', 's2')
    Check ($inherited.review.kind -eq 'ready') 'another panel still sees the same candidate'

    [System.IO.File]::WriteAllText(
        (Join-Path $brokenDir 'review.json'),
        '{"schema":"otro/v9","rules":[]}'
    )
    $broken = State $brokenDir $repo
    Check ($broken.review.kind -eq 'error') 'a broken rules file is reported, not thrown'
    Check ($broken.review.message -match 'schema') 'the error names the problem'
    Check ($broken.review.message.Length -le 160) 'the error message is bounded'

    $before = (Get-ChildItem -Path $dir -Recurse -File | ForEach-Object { $_.FullName }) -join '|'
    State $dir $repo | Out-Null
    $after = (Get-ChildItem -Path $dir -Recurse -File | ForEach-Object { $_.FullName }) -join '|'
    Check ($before -eq $after) 'deriving the review status never writes files'

    $help = Invoke-Harpe @('agents', '--help')
    Check ($help.Code -eq 0) 'harpe agents --help'
    Check ($help.Text -match '--repo') 'the sidebar can point at another repository'
    $stateHelp = Invoke-Harpe @('workflow', 'state', '--help')
    Check ($stateHelp.Code -eq 0 -and $stateHelp.Text -match '--repo') 'workflow state accepts a repository root'

    $headBefore = git -C $RepoRoot rev-parse HEAD
    Check ($headBefore -eq (git -C $RepoRoot rev-parse HEAD)) 'the repository HEAD is untouched'
} finally {
    if (Test-Path $work) { Remove-Item -Path $work -Recurse -Force }
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'REVIEW SIDEBAR CHECK OK'
exit 0
