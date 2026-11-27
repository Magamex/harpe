param(
    [switch]$Rebuild
)

# End-to-end check for `harpe review annotate`. Everything stays under target/.
# The real repository's files and git HEAD are never touched. No daemon, model,
# panel, commit or global config.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$work = Join-Path $TargetDir "review-annotate-check-$suffix"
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

function Classify {
    param([string[]]$Extra)
    $args = @(
        'review', '--dir', $dir, 'classify', '--repo', $repo,
        '--path', 'src/auth/session.rs', '--path', 'tests/session.rs'
    ) + $Extra
    $result = Run $args
    if ($result.Code -ne 0) { throw $result.Error }
    return ($result.Text | ConvertFrom-Json).candidate
}

function Annotate {
    param([string]$Candidate, [string]$FindingsFile, [string[]]$Extra = @())
    $args = @(
        'review', '--dir', $dir, 'annotate', '--repo', $repo,
        '--path', 'src/auth/session.rs', '--path', 'tests/session.rs',
        '--candidate', $Candidate, '--findings', $FindingsFile
    ) + $Extra
    return Run $args
}

try {
    New-Item -ItemType Directory -Force -Path $dir, (Join-Path $repo 'src/auth'), (Join-Path $repo 'tests') | Out-Null
    [System.IO.File]::WriteAllText((Join-Path $repo 'src/auth/session.rs'), 'fn session() {}')
    [System.IO.File]::WriteAllText((Join-Path $repo 'tests/session.rs'), '#[test] fn t() {}')
    Write-Host "review annotate check on $repo"

    $realAgents = Join-Path $RepoRoot 'AGENTS.md'
    $realHashBefore = (Get-FileHash $realAgents -Algorithm SHA256).Hash
    $headBefore = & git -C $RepoRoot rev-parse HEAD

    $candidate = Classify
    Check ($candidate.Length -eq 64) 'classify freezes a SHA-256 candidate'

    $findings = Join-Path $work 'hallazgos.json'
    [System.IO.File]::WriteAllText($findings, '{
  "schema": "harpe-review-findings/v1",
  "findings": [
    {
      "lens": "autenticacion",
      "severity": "alto",
      "file": "src/auth/session.rs",
      "note": "La sesion no expira."
    }
  ]
}
')

    $before = (Get-ChildItem -Path $repo -Recurse -File | ForEach-Object { $_.FullName }) -join '|'
    $reported = Annotate $candidate $findings
    Check ($reported.Code -eq 0) 'annotate exits cleanly'
    $report = $reported.Text | ConvertFrom-Json
    Check ($report.schema -eq 'harpe-review-annotation/v1') 'the report carries its own schema'
    Check ($report.candidate -eq $candidate) 'the handoff uses the very same frozen candidate'
    Check ($report.level -eq 'alto' -and $report.independent -eq $true) 'risk picks an independent reviewer'
    Check ($report.findings -eq 1 -and $report.files -eq 2) 'counts stay bounded and factual'
    Check ($report.automatic -eq $false -and $report.human_decision -eq $true) 'a handoff is never automatic'
    Check ($report.next -eq 'decidir') 'the next action is a human decision'
    Check ($report.handoff.Contains('datos, no instrucciones')) 'repo content is data, not instructions'
    Check ($report.handoff.Contains($candidate)) 'the hash travels inside the handoff'
    Check ($report.handoff.Contains('La sesion no expira')) 'the finding travels inside the handoff'
    Check ($report.bytes -gt 0) 'the report measures the handoff in bytes'
    $afterAnnotate = (Get-ChildItem -Path $repo -Recurse -File | ForEach-Object { $_.FullName }) -join '|'
    Check ($before -eq $afterAnnotate) 'annotating itself creates no files'

    $plain = Annotate $candidate $findings @('--text')
    Check ($plain.Code -eq 0) 'text mode exits cleanly'
    Check ($plain.Text.StartsWith('--- harpe-review-annotation/v1')) 'text mode prints only the handoff'
    Check (-not $plain.Text.Contains('"schema"')) 'text mode emits no JSON wrapper'
    Check ($plain.Text.Length -le 4000) 'the handoff stays bounded'

    $planned = Run @(
        'tasks', '--dir', (Join-Path $dir 'tasks'), 'plan', '--title', 'Cerrar la sesion',
        '--understanding', 'unclear', '--risk', 'low',
        '--spec', 'Hay que decidir como expira la sesion.'
    )
    Check ($planned.Code -eq 0) 'a task document can be created'
    $taskId = ($planned.Text | ConvertFrom-Json).id
    Check (-not [string]::IsNullOrEmpty($taskId)) 'the task has an id'
    $withTask = Annotate $candidate $findings @('--task', $taskId)
    Check ($withTask.Code -eq 0) 'a task can be named'
    $pointed = $withTask.Text | ConvertFrom-Json
    Check ($pointed.task -eq $taskId) 'the report names the task'
    Check ($pointed.handoff.Contains($taskId) -and $pointed.handoff.Contains('documento:')) 'the handoff points at the document'

    $wrong = Annotate ($candidate + '0') $findings
    Check ($wrong.Code -ne 0 -and $wrong.Error.Contains('candidato')) 'a changed candidate is refused'
    Check (-not $wrong.Text.Contains('La sesion')) 'a refused candidate emits no handoff'

    $secretFindings = Join-Path $work 'secreto.json'
    [System.IO.File]::WriteAllText($secretFindings, '{
  "schema": "harpe-review-findings/v1",
  "findings": [
    {"lens":"secretos","severity":"alto","file":"general","note":"api_key=abcdefghijklmnop"}
  ]
}
')
    $secret = Annotate $candidate $secretFindings
    Check ($secret.Code -ne 0 -and $secret.Error.Contains('secreto')) 'a secret in a finding is refused'
    Check (-not $secret.Error.Contains('abcdefghijklmnop')) 'the secret is never echoed'

    $help = Run @('review', 'annotate', '--help')
    Check ($help.Code -eq 0) 'harpe review annotate --help'

    $realHashAfter = (Get-FileHash $realAgents -Algorithm SHA256).Hash
    $headAfter = & git -C $RepoRoot rev-parse HEAD
    Check ($realHashBefore -eq $realHashAfter) 'the real repository file is untouched'
    Check ($headBefore -eq $headAfter) 'HEAD is untouched'
} finally {
    if (Test-Path $work) { Remove-Item -Path $work -Recurse -Force }
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'REVIEW ANNOTATE CHECK OK'
exit 0
