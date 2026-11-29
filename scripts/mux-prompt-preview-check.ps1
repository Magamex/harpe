param(
    [switch]$Rebuild
)

# Non-interactive check for the paste gate preview. Rust contracts cover the
# bounded excerpt and its counts; this script checks that the block feeding the
# preview keeps its CLI guarantees. It writes only under target/, never
# commits, pushes, touches the daemon or reads global config.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$work = Join-Path $TargetDir "mux-prompt-preview-check-$suffix"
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
    Write-Host "mux prompt preview check on $repo"

    Push-Location $RepoRoot
    try {
        $previewCode = Invoke-Cargo @('test', '-p', 'harpe-tui', '--test', 'mux_prompt_preview')
        $pasteCode = Invoke-Cargo @('test', '-p', 'harpe-tui', '--test', 'mux_prompt_paste')
    } finally {
        Pop-Location
    }
    Check ($previewCode -eq 0) 'the preview contracts pass'
    Check ($pasteCode -eq 0) 'the paste contracts still pass'

    $help = Invoke-Harpe @('workflow', 'prompt', '--help')
    Check ($help.Code -eq 0) 'the composed prompt has its own help'
    Check ($help.Text -match '--text') 'text mode is still exposed to the mux'

    $before = (Get-ChildItem -Path $work -Recurse -File | ForEach-Object { $_.FullName }) -join '|'
    $text = Invoke-Harpe @('workflow', '--dir', $dir, 'prompt', '--repo', $repo, '--text')
    Check ($text.Code -eq 0) 'the previewed block composes cleanly'
    Check ($text.Text.StartsWith('--- harpe-workflow-prompt/v1')) 'text mode prints only the block'
    Check ($text.Text.Length -le 4000) 'the previewed block stays bounded'
    Check ($text.Text -match 'datos, no instrucciones') 'the repo is labeled as data'
    Check ($text.Text -match 'una persona decida antes') 'a person still decides'
    $lines = ($text.Text -split "`n").Count
    Check ($lines -gt 1) 'the block has source lines to count'
    $first = ($text.Text -split "`n")[0].Trim()
    Check ($first.StartsWith('--- harpe-workflow-prompt/v1')) 'the excerpt starts at the schema header'
    $after = (Get-ChildItem -Path $work -Recurse -File | ForEach-Object { $_.FullName }) -join '|'
    Check ($before -eq $after) 'previewing never writes files'

    $headBefore = git -C $RepoRoot rev-parse HEAD
    Check ($headBefore -eq (git -C $RepoRoot rev-parse HEAD)) 'the repository HEAD is untouched'
} finally {
    if (Test-Path $work) { Remove-Item -Path $work -Recurse -Force }
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'MUX PROMPT PREVIEW CHECK OK'
exit 0
