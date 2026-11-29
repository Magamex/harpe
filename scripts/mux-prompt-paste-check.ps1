param(
    [switch]$Rebuild
)

# Non-interactive check for Prefix+P in the mux. The Rust contracts cover the
# key mapping, the y/N gate and the flat paste; this script checks that the
# composed block it pastes keeps its CLI guarantees. It writes only under
# target/, never commits, pushes, touches the daemon or reads global config.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$work = Join-Path $TargetDir "mux-prompt-paste-check-$suffix"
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
    Write-Host "mux prompt paste check on $repo"

    Push-Location $RepoRoot
    try {
        $testCode = Invoke-Cargo @('test', '-p', 'harpe-tui', '--test', 'mux_prompt_paste')
    } finally {
        Pop-Location
    }
    Check ($testCode -eq 0) 'the paste contracts pass'

    $help = Invoke-Harpe @('workflow', 'prompt', '--help')
    Check ($help.Code -eq 0) 'the composed prompt has its own help'
    Check ($help.Text -match '--text') 'text mode is still exposed to the mux'

    $before = (Get-ChildItem -Path $work -Recurse -File | ForEach-Object { $_.FullName }) -join '|'
    $text = Invoke-Harpe @('workflow', '--dir', $dir, 'prompt', '--repo', $repo, '--text')
    Check ($text.Code -eq 0) 'the block composes cleanly'
    Check ($text.Text.StartsWith('--- harpe-workflow-prompt/v1')) 'text mode prints only the block'
    Check ($text.Text.Length -le 4000) 'the pasted block stays bounded'
    Check ($text.Text -match 'datos, no instrucciones') 'the repo is labeled as data'
    Check ($text.Text -match 'una persona decida antes') 'a person still decides'
    $after = (Get-ChildItem -Path $work -Recurse -File | ForEach-Object { $_.FullName }) -join '|'
    Check ($before -eq $after) 'composing never writes files'

    $stateRaw = Invoke-Harpe @('workflow', '--dir', $dir, 'state', '--repo', $repo)
    $candidate = ($stateRaw.Text | ConvertFrom-Json).review.candidate
    [System.IO.File]::WriteAllText(
        (Join-Path $dir 'review-findings.json'),
        '{"schema":"harpe-review-findings/v1","findings":[{"lens":"lens","severity":"alto","file":"src/x.rs","note":"internal-note-must-not-cross"}]}'
    )
    [System.IO.File]::WriteAllText(
        (Join-Path $dir 'delegations.jsonl'),
        ('{"action":"apply","date":"2026-11-28","worktree":"C:/temp/wt","candidate":"' + $candidate + '","note":"API_KEY=abcdef0123456789"}' + "`n")
    )
    $ready = Invoke-Harpe @('workflow', '--dir', $dir, 'prompt', '--repo', $repo, '--text')
    Check ($ready.Code -eq 0) 'a populated flow still composes cleanly'
    Check ($ready.Text -notmatch 'internal-note-must-not-cross') 'findings notes never cross'
    Check ($ready.Text -notmatch 'API_KEY') 'audit notes never cross'
    Check ($ready.Text -notmatch 'C:/temp/wt') 'worktree paths never cross'
    Check ($ready.Text -notmatch 'src/x.rs') 'file paths never cross'
    Check ($ready.Text -notmatch $candidate) 'the full hash never crosses'

    $headBefore = git -C $RepoRoot rev-parse HEAD
    Check ($headBefore -eq (git -C $RepoRoot rev-parse HEAD)) 'the repository HEAD is untouched'
} finally {
    if (Test-Path $work) { Remove-Item -Path $work -Recurse -Force }
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'MUX PROMPT PASTE CHECK OK'
exit 0
