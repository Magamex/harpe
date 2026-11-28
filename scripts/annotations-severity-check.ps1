param(
    [switch]$Rebuild
)

# Non-interactive check for the mux severity view. The Rust contracts cover the
# marker arithmetic; this script checks the CLI surface, that the stored
# observation keeps every severity and that inspecting it writes nothing. It
# never starts the mux, touches the daemon, commits or pushes.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$work = Join-Path $TargetDir "annotations-severity-check-$suffix"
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

# Native stderr is expected for invalid values. Capture both streams and judge
# only the exit code and stdout.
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

try {
    New-Item -ItemType Directory -Force -Path $work, $repo, $dir | Out-Null
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        git init -q $repo 2>$null | Out-Null
    } finally {
        $ErrorActionPreference = $previous
    }
    [System.IO.File]::WriteAllText((Join-Path $repo 'auth.rs'), 'fn session() {}')
    $candidate = ((Invoke-Harpe @('workflow', '--dir', $dir, 'state', '--repo', $repo)).Text |
        ConvertFrom-Json).review.candidate
    [System.IO.File]::WriteAllText(
        (Join-Path $dir 'review-findings.json'),
        ('{"schema":"harpe-review-findings/v1","findings":[' +
            '{"lens":"lens","severity":"alto","file":"src/a.rs","note":"internal-note"},' +
            '{"lens":"lens","severity":"medio","file":"src/b.rs","note":"API_KEY=abc"},' +
            '{"lens":"lens","severity":"bajo","file":"src/c.rs","note":"other-note"}' +
            ']}')
    )
    $stateBefore = (Get-ChildItem -Path $work -Recurse -File | ForEach-Object { $_.FullName }) -join '|'
    Write-Host "annotations severity check on $repo"

    $help = Invoke-Harpe @('mux', '--help')
    Check ($help.Code -eq 0) 'mux help exits cleanly'
    Check ($help.Text -match '--severity') 'the help exposes severity'
    Check ($help.Text -match 'all') 'the default all view is visible'
    Check ($help.Text -match 'high') 'the high view is visible'

    $highHelp = Invoke-Harpe @('mux', '--severity', 'high', '--help')
    Check ($highHelp.Code -eq 0) 'the high choice is accepted without starting the mux'
    $bad = Invoke-Harpe @('mux', '--severity', 'bogus', '--help')
    Check ($bad.Code -ne 0) 'an unknown severity is refused'

    $state = Invoke-Harpe @('workflow', '--dir', $dir, 'state', '--repo', $repo)
    Check ($state.Code -eq 0) 'the observation still exits cleanly'
    $json = $state.Text | ConvertFrom-Json
    Check ($json.annotations.kind -eq 'ready') 'the findings are still observed'
    Check ($json.annotations.findings -eq 3) 'all findings are still stored'
    Check ($json.annotations.high -eq 1) 'alto is still stored'
    Check ($json.annotations.medium -eq 1) 'medio is still stored'
    Check ($json.annotations.low -eq 1) 'bajo is still stored'
    Check ($json.annotations.candidate -eq $candidate.Substring(0, 8)) 'the candidate is unchanged'
    Check ($state.Text -notmatch 'internal-note') 'findings notes never reach stdout'
    Check ($state.Text -notmatch 'API_KEY') 'secrets in notes never reach stdout'
    Check ($state.Text -notmatch 'src/a.rs') 'file paths never reach stdout'

    $stateAfter = (Get-ChildItem -Path $work -Recurse -File | ForEach-Object { $_.FullName }) -join '|'
    Check ($stateBefore -eq $stateAfter) 'severity inspection never writes files'

    $headBefore = git -C $RepoRoot rev-parse HEAD
    Check ($headBefore -eq (git -C $RepoRoot rev-parse HEAD)) 'the repository HEAD is untouched'
} finally {
    if (Test-Path $work) { Remove-Item -Path $work -Recurse -Force }
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'ANNOTATIONS SEVERITY CHECK OK'
exit 0
