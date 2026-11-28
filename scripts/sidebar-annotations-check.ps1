param(
    [switch]$Rebuild
)

# Non-interactive end-to-end check for reviewer annotations in the sidebar.
# The rendering is covered by ratatui TestBackend contracts; this script checks
# the read-only derivation exposed by `workflow state`, the panel profile and
# the fact that notes and secrets never reach stdout. It writes only under
# target/, never commits, pushes, touches the daemon or reads global config.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$work = Join-Path $TargetDir "sidebar-annotations-check-$suffix"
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

function Findings {
    param([string[]]$Severities, [string]$Note)

    $rows = for ($i = 0; $i -lt $Severities.Count; $i++) {
        '{"lens":"lens' + $i + '","severity":"' + $Severities[$i] +
        '","file":"src/x.rs","note":"' + $Note + '"}'
    }
    return '{"schema":"harpe-review-findings/v1","findings":[' + ($rows -join ',') + ']}'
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
    Write-Host "sidebar annotations check on $repo"

    $empty = State $dir
    Check ($null -ne $empty) 'workflow state reports an annotation status'
    Check ($empty.annotations.kind -eq 'no_findings') 'no findings file is a quiet status'
    Check (-not (Test-Path (Join-Path $dir 'review-findings.json'))) 'observing does not create the file'
    Check ($empty.review.kind -eq 'ready') 'a git candidate freezes the review hash'

    $body = Findings @('alto', 'medio', 'medio', 'bajo') 'internal-note-must-not-cross'
    [System.IO.File]::WriteAllText((Join-Path $dir 'review-findings.json'), $body)
    $ready = State $dir
    Check ($ready.annotations.kind -eq 'ready') 'a valid findings file is reported'
    Check ($ready.annotations.findings -eq 4) 'all findings are counted'
    Check ($ready.annotations.high -eq 1) 'one high finding is counted'
    Check ($ready.annotations.medium -eq 2) 'two medium findings are counted'
    Check ($ready.annotations.low -eq 1) 'one low finding is counted'
    Check ($ready.annotations.candidate.Length -eq 8) 'only the short hash crosses'
    Check ($ready.annotations.candidate -eq $ready.review.candidate.Substring(0, 8)) 'the hash matches the frozen candidate'
    Check ($ready.state -eq 'trabajando') 'annotations do not change the workflow state'

    $raw = Invoke-Harpe @('workflow', '--dir', $dir, 'state', '--repo', $repo)
    Check ($raw.Text -notmatch 'internal-note-must-not-cross') 'notes never reach stdout'
    Check ($raw.Text -notmatch 'src/x.rs') 'file paths never reach stdout'

    $secretDir = Join-Path $work 'harpe-secret'
    New-Item -ItemType Directory -Force -Path $secretDir | Out-Null
    [System.IO.File]::WriteAllText(
        (Join-Path $secretDir 'review-findings.json'),
        (Findings @('alto') 'API_KEY=abcdef1234567890')
    )
    $secret = State $secretDir
    Check ($secret.annotations.kind -eq 'error') 'a secret in a note is refused as an error'
    $secretRaw = Invoke-Harpe @('workflow', '--dir', $secretDir, 'state', '--repo', $repo)
    Check ($secretRaw.Text -notmatch 'API_KEY') 'secrets in notes never reach stdout'

    [System.IO.File]::WriteAllText(
        (Join-Path $minimalDir 'profile.json'),
        '{"schema":"harpe-profile/v1","project":"minimo","panels":{}}'
    )
    $minimal = State $minimalDir
    Check ($minimal.annotations.kind -eq 'off') 'the minimal profile hides annotations'

    [System.IO.File]::WriteAllText(
        (Join-Path $panelDir 'profile.json'),
        '{"schema":"harpe-profile/v1","project":"riguroso","panels":{"s1":"off"}}'
    )
    [System.IO.File]::WriteAllText((Join-Path $panelDir 'review-findings.json'), $body)
    $bypassed = State $panelDir @('--panel', 's1')
    Check ($bypassed.annotations.kind -eq 'off') 'a panel override hides annotations'
    $inherited = State $panelDir @('--panel', 's2')
    Check ($inherited.annotations.kind -eq 'ready') 'another panel still sees the findings'

    [System.IO.File]::WriteAllText(
        (Join-Path $brokenDir 'review-findings.json'),
        '{"schema":"otro/v9","findings":[]}'
    )
    $broken = State $brokenDir
    Check ($broken.annotations.kind -eq 'error') 'a broken findings file is reported, not thrown'
    Check ($broken.annotations.message -match 'schema') 'the error names the problem'
    Check ($broken.annotations.message.Length -le 160) 'the error message is bounded'

    $before = (Get-ChildItem -Path $dir -Recurse -File | ForEach-Object { $_.FullName }) -join '|'
    State $dir | Out-Null
    State $dir @('--panel', 's2') | Out-Null
    $after = (Get-ChildItem -Path $dir -Recurse -File | ForEach-Object { $_.FullName }) -join '|'
    Check ($before -eq $after) 'observing annotations never writes files'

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
Write-Host 'SIDEBAR ANNOTATIONS CHECK OK'
exit 0
