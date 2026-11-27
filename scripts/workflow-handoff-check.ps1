param(
    [switch]$Rebuild
)

# Non-interactive end-to-end check for the deterministic step handoff. It writes
# only under target/, never commits, pushes, touches the daemon or reads global
# config. No model is called: the CLI only prints a bounded block to paste.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$work = Join-Path $TargetDir "workflow-handoff-check-$suffix"
$dir = Join-Path $work 'harpe'
$tasksDir = Join-Path $dir 'tasks'
$receiptsDir = Join-Path $dir 'receipts'
$config = Join-Path $work 'checks.json'
$candidate = Join-Path $work 'candidate.txt'
$relativeCandidate = "target/workflow-handoff-check-$suffix/candidate.txt"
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

function Handoff {
    param([string[]]$Extra = @())
    return (& $harpe workflow --dir $dir handoff --repo $RepoRoot @Extra | ConvertFrom-Json)
}

function Handoff-Raw {
    param([string[]]$Extra = @())
    return (& $harpe workflow --dir $dir handoff --repo $RepoRoot @Extra | Out-String)
}

function Set-Pending {
    param([string]$Path, [string[]]$Lines)
    $raw = [System.IO.File]::ReadAllText($Path)
    $body = (($Lines | ForEach-Object { "- $_" }) -join "`n")
    $updated = [regex]::Replace(
        $raw,
        '(?ms)^## Pendiente\r?\n.*\z',
        "## Pendiente`n`n$body`n"
    )
    [System.IO.File]::WriteAllText($Path, $updated)
}

function Files {
    return @(Get-ChildItem -Path $work -Recurse -File | ForEach-Object { $_.FullName } | Sort-Object) -join '|'
}

try {
    New-Item -ItemType Directory -Force -Path $dir, $tasksDir, $receiptsDir | Out-Null
    Set-Content -Path $candidate -Value 'version-1' -Encoding ASCII
    $passing = @'
{
  "checks": [
    { "name": "saludo", "command": ["cmd.exe", "/c", "echo recibo-ok"] }
  ],
  "findings": []
}
'@
    [System.IO.File]::WriteAllText($config, $passing)
    Write-Host "workflow handoff check on $dir"

    $empty = Handoff
    Check ($LASTEXITCODE -eq 0 -and $empty.schema -eq 'harpe-workflow-handoff/v1') 'the report carries its own schema'
    Check ($empty.state -eq 'trabajando' -and $empty.kind -eq 'continue' -and $empty.rule -eq 'working') 'no evidence names continuar'
    Check ($empty.automatic -eq $false -and $empty.human_decision -eq $false) 'the step is never automatic'
    Check ($empty.delegation.delegations -eq 0 -and $empty.delegation.measured -eq 0) 'an absent audit is an empty value'
    Check ($empty.handoff -match 'datos, no' -and $empty.handoff -match 'no ejecuta nada') 'the prompt marks data and refuses execution'
    Check ($empty.handoff.Length -le 4000 -and $empty.profile -eq 'equilibrado') 'the prompt is bounded and the profile is visible'

    $worktree = (Join-Path $work 'aislado').Replace('\', '/')
    $other = (Join-Path $work 'otro').Replace('\', '/')
    $audit = @(
        "{`"action`":`"apply`",`"candidate`":`"abc123`",`"worktree`":`"$worktree`",`"reason`":`"explorar`",`"files`":2,`"bytes`":128}",
        "{`"action`":`"outcome`",`"candidate`":`"abc123`",`"worktree`":`"$worktree`",`"verdict`":`"valio`",`"note`":`"CLAVE_SECRETA=abcdef123456`"}",
        "{`"action`":`"apply`",`"candidate`":`"def456`",`"worktree`":`"$other`",`"reason`":`"verificar`",`"files`":3,`"bytes`":256}"
    ) -join "`n"
    [System.IO.File]::WriteAllText((Join-Path $dir 'delegations.jsonl'), $audit)

    $valued = Handoff
    Check ($valued.delegation.delegations -eq 2) 'the delegation value is a plain summary'
    Check ($valued.delegation.measured -eq 1 -and $valued.delegation.pending -eq 1) 'measured and pending delegations are separated'
    Check ($valued.delegation.valio -eq 1 -and $valued.delegation.ratio_percent -eq 100) 'the verdict ratio is a whole percentage'
    Check ($valued.delegation.files -eq 5 -and $valued.delegation.bytes -eq 384) 'total cost counts audited files and bytes'
    Check ($valued.delegation.measured_files -eq 2 -and $valued.delegation.measured_bytes -eq 128) 'measured cost stays separate'
    Check ($valued.handoff -match '384 bytes' -and $valued.handoff -match '100%') 'the prompt publishes only the useful numbers'
    Check (-not $valued.handoff.Contains('CLAVE_SECRETA') -and -not $valued.handoff.Contains('abc123')) 'notes and hashes never cross into the handoff'
    Check (-not $valued.handoff.Contains($worktree) -and -not $valued.handoff.Contains($other)) 'worktree paths never cross into the handoff'

    & $harpe receipts --dir $receiptsDir check --repo $RepoRoot `
        --config $config --path $relativeCandidate | ConvertFrom-Json | Out-Null
    Check ($LASTEXITCODE -eq 0) 'a passing receipt can be created'
    $ready = Handoff
    Check ($ready.state -eq 'listo' -and $ready.kind -eq 'deliver') 'passing evidence without tasks names entregar'
    Check ($ready.human_decision -eq $true -and $ready.handoff -match 'entregar') 'delivering is marked as a human step'

    $plan = & $harpe tasks --dir $tasksDir plan --title 'Migrar esquema' `
        --understanding unclear --risk low --spec 'Hay que decidir el formato.' | ConvertFrom-Json
    $taskPath = Join-Path $tasksDir ($plan.id + '.md')
    & $harpe tasks --dir $tasksDir update $plan.id --pending 'Falta cerrar el esquema' | Out-Null
    Check ($LASTEXITCODE -eq 0) 'an open task can be written'
    $verifying = Handoff
    Check ($verifying.state -eq 'verificando' -and $verifying.rule -eq 'verifying') 'an open task with evidence names verificar'
    Check ($verifying.kind -eq 'verify' -and $verifying.handoff -match 'verificar') 'verificar is the named step'

    Set-Pending $taskPath @('decision: should we accept the rollback?')
    $decision = Handoff
    Check ($decision.state -like 'necesita*' -and $decision.kind -eq 'decide') 'an explicit ask names decidir'
    Check ($decision.human_decision -eq $true -and $decision.automatic -eq $false) 'a decision is never automatic'

    $text = Handoff-Raw @('--text')
    Check ($text.StartsWith('--- harpe-workflow-handoff/v1')) 'text mode prints only the paste-ready block'
    Check (-not $text.Contains('"schema"') -and $text -match 'Paso ') 'text mode hides the JSON wrapper'
    Check ($text.Length -le 4000 -and -not $text.Contains('CLAVE_SECRETA')) 'text mode stays bounded and clean'

    [System.IO.File]::WriteAllText(
        (Join-Path $dir 'profile.json'),
        '{"schema":"harpe-profile/v1","project":"riguroso","panels":{"away":"off"}}'
    )
    $off = Handoff-Raw @('--panel', 'away', '--text')
    Check ($off -match 'continuar' -and $off -match 'regla: working') 'a panel off keeps the total step'

    $before = Files
    Handoff | Out-Null
    $after = Files
    Check ($before -eq $after) 'deriving the handoff never writes files'

    $help = & $harpe workflow --help 2>$null | Out-String
    Check ($LASTEXITCODE -eq 0 -and $help -match 'handoff') 'harpe workflow --help exposes handoff'
    & $harpe workflow handoff --help 2>$null | Out-Null
    Check ($LASTEXITCODE -eq 0) 'harpe workflow handoff --help'
} finally {
    if (Test-Path $work) { Remove-Item -Path $work -Recurse -Force }
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'WORKFLOW HANDOFF CHECK OK'
exit 0
