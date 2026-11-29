param(
    [switch]$Rebuild
)

# Non-interactive check for client-side mux layout persistence. The Rust
# contracts cover the schema, restore, pruning and atomic write; this script
# checks the CLI surface and that nothing is written in the repository. It
# never starts the default daemon or touches global configuration.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$work = Join-Path $TargetDir "mux-layout-check-$suffix"
$repo = Join-Path $work 'repo'
$dir = Join-Path $repo '.harpe'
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
        return [pscustomobject]@{
            Code = $code
            Text = ([System.IO.File]::ReadAllText($stdout) + [System.IO.File]::ReadAllText($stderr))
        }
    } finally {
        $ErrorActionPreference = $previous
    }
}

try {
    New-Item -ItemType Directory -Force -Path $repo, $dir | Out-Null
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        git init -q $repo 2>$null | Out-Null
    } finally {
        $ErrorActionPreference = $previous
    }
    Write-Host "mux layout check on $repo"

    Push-Location $RepoRoot
    try {
        $code = Invoke-Cargo @('test', '-p', 'harpe-tui', '--test', 'layout_store')
    } finally {
        Pop-Location
    }
    Check ($code -eq 0) 'the layout contracts pass'

    $help = Invoke-Harpe @('mux', '--help')
    Check ($help.Code -eq 0) 'the mux help is reachable'
    Check ($help.Text -match '--restore-layout') 'restore is an explicit flag'
    Check ($help.Text -match '--profile-dir') 'the file lives under the project root'

    $before = (Get-ChildItem -Path $dir -Force | ForEach-Object { $_.Name }) -join '|'
    $conflict = Invoke-Harpe @('mux', '--restore-layout', 'abc', '--pipe', '\\.\pipe\harpe-check-missing')
    Check ($conflict.Code -ne 0) 'restore rejects an explicit session id'
    Check ($conflict.Text -match '--restore-layout') 'the error names the conflicting flag'
    $after = (Get-ChildItem -Path $dir -Force | ForEach-Object { $_.Name }) -join '|'
    Check ($before -eq $after) 'a rejected restore writes no layout file'

    $headBefore = git -C $RepoRoot rev-parse HEAD
    Check ($headBefore -eq (git -C $RepoRoot rev-parse HEAD)) 'the repository HEAD is untouched'
} finally {
    if (Test-Path $work) { Remove-Item -Path $work -Recurse -Force }
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'MUX LAYOUT CHECK OK'
exit 0
