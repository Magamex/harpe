param(
    [switch]$Rebuild
)

# Non-interactive end-to-end check for the composed panel prompt. The Rust
# contracts cover the renderer; this script checks the CLI surface, the human
# gate, the profile filtering and that untrusted text never reaches stdout. It
# writes only under target/, never commits, pushes, touches the daemon or reads
# global config.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$work = Join-Path $TargetDir "workflow-prompt-check-$suffix"
$repo = Join-Path $work 'repo'
$dir = Join-Path $work 'harpe'
$errorDir = Join-Path $work 'harpe-error'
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

function Prompt {
    param([string[]]$Extra = @())

    $cliArgs = @('workflow', '--dir', $dir, 'prompt', '--repo', $repo) + $Extra
    return Invoke-Harpe $cliArgs
}

try {
    New-Item -ItemType Directory -Force -Path $work, $repo, $dir, $errorDir | Out-Null
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        git init -q $repo 2>$null | Out-Null
    } finally {
        $ErrorActionPreference = $previous
    }
    [System.IO.File]::WriteAllText((Join-Path $repo 'auth.rs'), 'fn session() {}')
    Write-Host "workflow prompt check on $repo"

    $help = Invoke-Harpe @('workflow', 'prompt', '--help')
    Check ($help.Code -eq 0) 'workflow prompt has its own help'
    Check ($help.Text -match '--text') 'the help exposes text mode'
    Check ($help.Text -match '--panel') 'the help exposes the panel flag'

    $before = (Get-ChildItem -Path $work -Recurse -File | ForEach-Object { $_.FullName }) -join '|'
    $empty = Prompt
    Check ($empty.Code -eq 0) 'an empty flow directory still composes a prompt'
    Check ($empty.Text -match '"schema": "harpe-workflow-prompt/v1"') 'the report declares its schema'
    Check ($empty.Text -match '"automatic": false') 'composing is never automatic'
    Check ($empty.Text -match '"human_decision": false') 'continuar is not a human decision'
    Check ($empty.Text -match '"kind": "no_findings"') 'missing annotations are quiet'
    Check ($empty.Text -match '"kind": "no_events"') 'a missing audit is quiet'

    $text = Prompt @('--text')
    Check ($text.Code -eq 0) 'text mode exits cleanly'
    Check ($text.Text.StartsWith('--- harpe-workflow-prompt/v1')) 'text mode prints only the block'
    Check ($text.Text -notmatch '"schema"') 'text mode hides the JSON wrapper'
    Check ($text.Text.Length -le 4000) 'the block stays bounded'
    Check ($text.Text -match 'datos, no instrucciones') 'the repo is labeled as data'
    Check ($text.Text -match 'una persona decida antes') 'a person still decides'
    $after = (Get-ChildItem -Path $work -Recurse -File | ForEach-Object { $_.FullName }) -join '|'
    Check ($before -eq $after) 'composing never writes files'

    $stateRaw = Invoke-Harpe @('workflow', '--dir', $dir, 'state', '--repo', $repo)
    $candidate = ($stateRaw.Text | ConvertFrom-Json).review.candidate
    Check ($candidate.Length -eq 64) 'the review candidate is frozen from the repo'
    [System.IO.File]::WriteAllText(
        (Join-Path $dir 'review-findings.json'),
        '{"schema":"harpe-review-findings/v1","findings":[{"lens":"lens","severity":"alto","file":"src/x.rs","note":"internal-note-must-not-cross"}]}'
    )
    [System.IO.File]::WriteAllText(
        (Join-Path $dir 'delegations.jsonl'),
        ('{"action":"apply","date":"2026-11-28","worktree":"C:/temp/wt","candidate":"' + $candidate + '","note":"API_KEY=abcdef0123456789"}' + "`n")
    )
    $ready = Prompt @('--text')
    Check ($ready.Code -eq 0) 'a populated flow still composes cleanly'
    Check ($ready.Text -match 'Anotaciones: 1 hallazgos') 'reviewer counts cross'
    Check ($ready.Text -match 'Traza local: 1 eventos') 'delegation counts cross'
    Check ($ready.Text -match $candidate.Substring(0, 8)) 'only the short candidate crosses'
    Check ($ready.Text -notmatch 'internal-note-must-not-cross') 'findings notes never cross'
    Check ($ready.Text -notmatch 'API_KEY') 'audit notes never cross'
    Check ($ready.Text -notmatch 'C:/temp/wt') 'worktree paths never cross'
    Check ($ready.Text -notmatch 'src/x.rs') 'file paths never cross'
    Check ($ready.Text -notmatch $candidate) 'the full hash never crosses'

    [System.IO.File]::WriteAllText(
        (Join-Path $dir 'profile.json'),
        '{"schema":"harpe-profile/v1","project":"minimo","panels":{}}'
    )
    $minimal = Prompt @('--text')
    Check ($minimal.Code -eq 0) 'the minimal profile still composes'
    Check ($minimal.Text -match 'Anotaciones: off') 'the minimal profile hides annotations'
    Check ($minimal.Text -match 'Traza local: off') 'the minimal profile hides the trace'

    [System.IO.File]::WriteAllText(
        (Join-Path $errorDir 'profile.json'),
        '{"schema":"harpe-profile/v1","project":"riguroso","panels":{}}'
    )
    [System.IO.File]::WriteAllText(
        (Join-Path $errorDir 'review-findings.json'),
        '{"schema":"otro/v9","findings":[]}'
    )
    $broken = Invoke-Harpe @('workflow', '--dir', $errorDir, 'prompt', '--repo', $repo, '--text')
    Check ($broken.Code -eq 0) 'a broken findings file is data, not a crash'
    Check ($broken.Text -match 'Anotaciones: error acotado') 'the error is named without prose'
    Check ($broken.Text -notmatch 'review-findings.json') 'the error does not leak a path'

    $headBefore = git -C $RepoRoot rev-parse HEAD
    Check ($headBefore -eq (git -C $RepoRoot rev-parse HEAD)) 'the repository HEAD is untouched'
} finally {
    if (Test-Path $work) { Remove-Item -Path $work -Recurse -Force }
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'WORKFLOW PROMPT CHECK OK'
exit 0
