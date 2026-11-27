param(
    [switch]$Rebuild
)

# End-to-end check for `harpe guard undo`. Everything stays under target/: a
# throwaway repo and a private outside directory. The real repository's files
# and git HEAD are never touched. No daemon, model, commit or global config.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$work = Join-Path $TargetDir "guard-undo-check-$suffix"
$repo = Join-Path $work 'repo'
$outside = Join-Path $work 'outside'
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

function Run {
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

function Undo {
    param([string]$File, [string[]]$Extra)
    $repoRoot = $RepoRoot
    return Run (@('guard', '--repo', $repo, 'undo', '--file', $File) + $Extra)
}

function Seed {
    param([string]$Path, [string]$Original = '# original', [string]$Current = '# reemplazado')
    [System.IO.File]::WriteAllText($Path, $Original)
    [System.IO.File]::WriteAllText(($Path + '.harpe-backup'), $Original)
    [System.IO.File]::WriteAllText($Path, $Current)
}

try {
    New-Item -ItemType Directory -Force -Path $repo, $outside | Out-Null
    $target = Join-Path $repo 'AGENTS.md'
    Seed $target
    $backup = $target + '.harpe-backup'
    Write-Host "guard undo check on $repo"

    $realAgents = Join-Path $RepoRoot 'AGENTS.md'
    $realHashBefore = (Get-FileHash $realAgents -Algorithm SHA256).Hash
    $headBefore = & git -C $RepoRoot rev-parse HEAD

    $dry = Undo $target @()
    Check ($dry.Code -eq 0) 'a dry run exits cleanly'
    $report = $dry.Text | ConvertFrom-Json
    Check ($report.schema -eq 'harpe-guard-undo/v1') 'the report carries its own schema'
    Check ($report.restored -eq $false -and $report.approved -eq $false) 'a dry run never claims a restore'
    Check ($report.sha256.Length -eq 64) 'the report carries a bounded hash, not contents'
    Check ([System.IO.File]::ReadAllText($target) -eq '# reemplazado') 'a dry run leaves the target alone'

    $applied = Undo $target @('--approve')
    Check ($applied.Code -eq 0) 'an approved undo exits cleanly'
    $done = $applied.Text | ConvertFrom-Json
    Check ($done.restored -eq $true -and $done.approved -eq $true) 'the approved restore is reported'
    Check ([System.IO.File]::ReadAllText($target) -eq '# original') 'the backup bytes are restored'
    Check (Test-Path $backup) 'the backup survives the restore'
    Check ([System.IO.File]::ReadAllText($backup) -eq '# original') 'the backup bytes are unchanged'

    Seed $target
    Undo $target @('--approve') | Out-Null
    Check ([System.IO.File]::ReadAllText($backup) -eq '# original') 'a second undo cannot rewrite the earliest backup'

    $removed = Join-Path $repo 'borrado.md'
    Seed $removed
    Remove-Item $removed
    Undo $removed @('--approve') | Out-Null
    Check (Test-Path $removed) 'an undo can recreate a deleted target'

    $missing = Join-Path $repo 'sin-backup.md'
    [System.IO.File]::WriteAllText($missing, '# CLAVE_SECRETA=abcdefghijklmnopqrstuvwxyz')
    $refused = Undo $missing @('--approve')
    Check ($refused.Code -ne 0 -and $refused.Error -match 'no hay backup') 'a missing backup is refused'
    Check (-not $refused.Error.Contains('CLAVE_SECRETA')) 'a secret is never echoed on error'
    Check (-not (Test-Path ($missing + '.harpe-backup'))) 'no backup is invented from current bytes'

    $ssh = Join-Path $repo '.ssh'
    New-Item -ItemType Directory -Force -Path $ssh | Out-Null
    $sensitive = Join-Path $ssh 'config'
    Seed $sensitive
    $denied = Undo $sensitive @('--allow-outside', '--approve')
    Check ($denied.Code -ne 0 -and $denied.Error -match '\.ssh') 'a sensitive target is denied even with --allow-outside'
    Check ([System.IO.File]::ReadAllText($sensitive) -eq '# reemplazado') 'the denied target is untouched'

    $outFile = Join-Path $outside 'nota.md'
    Seed $outFile
    $outsideDenied = Undo $outFile @('--approve')
    Check ($outsideDenied.Code -ne 0 -and $outsideDenied.Error -match 'fuera') 'an outside target needs --allow-outside'
    $outsideAllowed = Undo $outFile @('--allow-outside', '--approve')
    Check ($outsideAllowed.Code -eq 0) 'an explicit allowance permits the outside undo'
    Check ([System.IO.File]::ReadAllText($outFile) -eq '# original') 'the outside target is restored'

    foreach ($name in @('undo')) {
        $help = Run @('guard', $name, '--help')
        Check ($help.Code -eq 0) "harpe guard $name --help"
    }

    $realHashAfter = (Get-FileHash $realAgents -Algorithm SHA256).Hash
    $headAfter = & git -C $RepoRoot rev-parse HEAD
    Check ($realHashBefore -eq $realHashAfter) 'the real repository file is untouched'
    Check ($headBefore -eq $headAfter) 'HEAD is untouched'
} finally {
    if (Test-Path $work) { Remove-Item -Path $work -Recurse -Force }
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'GUARD UNDO CHECK OK'
exit 0
