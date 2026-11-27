param(
    [switch]$Rebuild
)

# End-to-end check for guardrails: declared deny-list, read-only diagnosis,
# refused destinations and a backup before overwriting an instruction file.
# Everything runs inside target/ with a private current directory; the real
# repository's AGENTS.md and git HEAD are never touched.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$work = Join-Path $TargetDir "guard-check-$suffix"
$repo = Join-Path $work 'repo'
$instructions = Join-Path $repo '.harpe/instructions'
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

# Windows PowerShell turns native stderr into a terminating error when
# ErrorActionPreference is Stop; keep the exit code and silence stderr.
function Run {
    param([string[]]$Arguments)
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $text = (& $harpe @Arguments 2>$null | Out-String)
        return [pscustomobject]@{ Code = $LASTEXITCODE; Text = $text }
    } finally {
        $ErrorActionPreference = $previous
    }
}

function Tree {
    param([string]$Root)
    $paths = New-Object System.Collections.Generic.List[string]
    $pending = New-Object System.Collections.Generic.Queue[string]
    $pending.Enqueue($Root)
    while ($pending.Count -gt 0) {
        $dir = $pending.Dequeue()
        foreach ($item in (Get-ChildItem -LiteralPath $dir -Force)) {
            $paths.Add($item.FullName.Substring($Root.Length).TrimStart('\', '/'))
            if ($item.PSIsContainer) { $pending.Enqueue($item.FullName) }
        }
    }
    return @($paths | Sort-Object)
}

try {
    New-Item -ItemType Directory -Force -Path $instructions | Out-Null
    New-Item -ItemType Directory -Force -Path (Join-Path $repo '.ssh') | Out-Null
    [System.IO.File]::WriteAllText((Join-Path $repo 'AGENTS.md'), '# Proyecto')
    [System.IO.File]::WriteAllText((Join-Path $repo '.ssh/config'), 'Host ejemplo')
    $outside = Join-Path $work 'fuera.md'
    [System.IO.File]::WriteAllText($outside, '# Fuera')

    Write-Host "guard check on $repo"

    $headBefore = & git -C $RepoRoot rev-parse HEAD
    $realAgents = Join-Path $RepoRoot 'AGENTS.md'
    $realHashBefore = (Get-FileHash $realAgents -Algorithm SHA256).Hash

    $rulesResult = Run @('guard', 'rules')
    $rules = $rulesResult.Text | ConvertFrom-Json
    Check ($rulesResult.Code -eq 0 -and @($rules).Count -ge 20) 'the deny-list is declared'
    Check (@($rules | Where-Object { $_.pattern -eq '.ssh' }).Count -eq 1) '.ssh is denied'
    Check (@($rules | Where-Object { $_.pattern -eq '.env' }).Count -eq 1) '.env is denied'
    Check (@($rules | Where-Object { $_.pattern -eq 'id_rsa' }).Count -eq 1) 'private keys are denied'
    Check (@($rules | Where-Object { [string]::IsNullOrEmpty($_.reason) }).Count -eq 0) 'every rule explains itself'

    $before = Tree $work
    $diagnosis = Run @('guard', '--repo', $repo, 'check', '--file', 'AGENTS.md', '--file', '.ssh/config', '--file', '../fuera.md')
    $report = $diagnosis.Text | ConvertFrom-Json
    Check ($diagnosis.Code -eq 0 -and @($report).Count -eq 3) 'guard check prints a JSON report'
    Check ([bool]($report[0].allowed) -and [bool]($report[0].exists)) 'a project instruction file is allowed'
    Check (-not [bool]($report[1].allowed) -and $report[1].reason -match '\.ssh') 'a sensitive file is denied with a reason'
    Check (-not [bool]($report[2].allowed) -and $report[2].reason -match 'fuera') 'a path outside the repo is denied'
    Check (($before -join '|') -eq ((Tree $work) -join '|')) 'diagnosis writes no files'

    $allowed = Run @('guard', '--repo', $repo, 'check', '--file', '../fuera.md', '--allow-outside')
    $allowedReport = ($allowed.Text | ConvertFrom-Json)[0]
    Check ($allowed.Code -eq 0 -and [bool]($allowedReport.allowed)) '--allow-outside acknowledges a deliberate path'
    $stillDenied = Run @('guard', '--repo', $repo, 'check', '--file', '.ssh/config', '--allow-outside')
    Check ($stillDenied.Code -eq 0 -and -not [bool](($stillDenied.Text | ConvertFrom-Json)[0].allowed)) 'allow-outside never overrides a sensitive path'

    Run @('instructions', '--dir', $instructions, 'add', '--title', 'Convenciones', '--why', 'Sobrevive', '--context', 'general', '--body', 'Regla de prueba.') | Out-Null

    Push-Location $repo
    try {
        $sshTarget = Join-Path $repo '.ssh/config'
        $sshBefore = [System.IO.File]::ReadAllText($sshTarget)
        $sshInstall = Run @('instructions', '--dir', $instructions, 'install', '--file', '.ssh/config', '--apply', '--allow-outside')
        Check ($sshInstall.Code -ne 0) 'install refuses a sensitive destination'
        Check (([System.IO.File]::ReadAllText($sshTarget)) -eq $sshBefore) 'the sensitive file is untouched'

        $outsideInstall = Run @('instructions', '--dir', $instructions, 'install', '--file', $outside, '--apply')
        Check ($outsideInstall.Code -ne 0) 'install refuses a path outside the repo without confirmation'
        Check (([System.IO.File]::ReadAllText($outside)) -eq '# Fuera') 'the outside file is untouched'

        $agents = Join-Path $repo 'AGENTS.md'
        $original = [System.IO.File]::ReadAllText($agents)
        Check ((Run @('instructions', '--dir', $instructions, 'install', '--file', 'AGENTS.md', '--apply')).Code -eq 0) 'install works inside the repo'
        $backup = $agents + '.harpe-backup'
        Check (Test-Path $backup) 'a backup is written before overwriting configuration'
        Check (([System.IO.File]::ReadAllText($backup)) -eq $original) 'the backup holds the original text'
        $installed = [System.IO.File]::ReadAllText($agents)
        Check ($installed -match '<!-- harpe:instructions:start [0-9a-f]{12} -->') 'the block is installed'
        Check ((Run @('instructions', '--dir', $instructions, 'install', '--file', 'AGENTS.md', '--apply')).Code -eq 0) 'a second install is allowed'
        Check (([System.IO.File]::ReadAllText($backup)) -eq $original) 'the first backup is preserved'
        Check (([System.IO.File]::ReadAllText($agents)) -eq $installed) 'the second install is idempotent'
    } finally {
        Pop-Location
    }

    $headAfter = & git -C $RepoRoot rev-parse HEAD
    $realHashAfter = (Get-FileHash $realAgents -Algorithm SHA256).Hash
    Check ($headBefore -eq $headAfter) 'no commit was created'
    Check ($realHashBefore -eq $realHashAfter) 'the repository AGENTS.md was not touched'
    Check (-not (Test-Path ($realAgents + '.harpe-backup'))) 'no backup was written into the repository'

    Check ((Run @('guard', '--help')).Code -eq 0) 'harpe guard --help'
    Check ((Run @('guard', 'check', '--help')).Code -eq 0) 'harpe guard check --help'
    Check ((Run @('guard', 'rules', '--help')).Code -eq 0) 'harpe guard rules --help'
} finally {
    if (Test-Path $work) { Remove-Item -Path $work -Recurse -Force }
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'GUARD CHECK OK'
exit 0
