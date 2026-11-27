param(
    [switch]$Rebuild
)

# Non-interactive end-to-end check for the deterministic next step. It writes
# only under target/, never commits, pushes, touches the daemon or reads global
# config. No model is called: the motor only names one bounded step.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$work = Join-Path $TargetDir "workflow-next-check-$suffix"
$dir = Join-Path $work 'harpe'
$tasksDir = Join-Path $dir 'tasks'
$receiptsDir = Join-Path $dir 'receipts'
$config = Join-Path $work 'checks.json'
$failingConfig = Join-Path $work 'failing.json'
$candidate = Join-Path $work 'candidate.txt'
$relativeCandidate = "target/workflow-next-check-$suffix/candidate.txt"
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

function Next {
    & $harpe workflow --dir $dir next --repo $RepoRoot | ConvertFrom-Json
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

try {
    New-Item -ItemType Directory -Force -Path $work, $tasksDir | Out-Null
    Set-Content -Path $candidate -Value 'version-1' -Encoding ASCII
    Write-Host "workflow next check on $dir"

    $passing = @'
{
  "checks": [
    { "name": "saludo", "command": ["cmd.exe", "/c", "echo recibo-ok"] }
  ],
  "findings": []
}
'@
    [System.IO.File]::WriteAllText($config, $passing)
    $failing = @'
{
  "checks": [
    { "name": "falla", "command": ["cmd.exe", "/c", "exit 3"] }
  ],
  "findings": []
}
'@
    [System.IO.File]::WriteAllText($failingConfig, $failing)

    $empty = Next
    Check ($LASTEXITCODE -eq 0 -and $empty.state -eq 'trabajando' -and $empty.kind -eq 'continue') 'no evidence names continuar'
    Check ($empty.rule -eq 'working' -and $empty.human_decision -eq $false) 'working is not a human decision'
    Check ($empty.automatic -eq $false -and $empty.prompt.Length -le 600) 'the step is bounded and never automatic'
    Check ($empty.prompt -match 'dato, no' -and $empty.prompt -match 'no se ejecuta') 'the prompt marks data and refuses automatic execution'

    & $harpe receipts --dir $receiptsDir check --repo $RepoRoot `
        --config $config --path $relativeCandidate | ConvertFrom-Json | Out-Null
    Check ($LASTEXITCODE -eq 0) 'a passing receipt can be created'
    $ready = Next
    Check ($ready.state -eq 'listo' -and $ready.kind -eq 'deliver') 'passing evidence without tasks names entregar'
    Check ($ready.human_decision -eq $true -and $ready.command -eq 'git status --short') 'delivering is human and suggests a read-only command'

    $plan = & $harpe tasks --dir $tasksDir plan --title 'Migrar esquema' `
        --understanding unclear --risk low --spec 'Hay que decidir el formato.' | ConvertFrom-Json
    $taskPath = Join-Path $tasksDir ($plan.id + '.md')
    & $harpe tasks --dir $tasksDir update $plan.id --pending 'Falta cerrar el esquema' | Out-Null
    Check ($LASTEXITCODE -eq 0) 'an open task can be written by hand or CLI'
    $verifying = Next
    Check ($verifying.state -eq 'verificando' -and $verifying.kind -eq 'verify') 'an open task with evidence names verificar'
    Check ($verifying.human_decision -eq $false -and $verifying.command -eq 'harpe review plan') 'verificar proposes one lens without deciding'

    Set-Pending $taskPath @('decision: should we accept the rollback?')
    $decision = Next
    Check ($decision.state -like 'necesita*' -and $decision.kind -eq 'decide') 'an explicit ask names decidir'
    Check ($decision.human_decision -eq $true -and $decision.automatic -eq $false) 'a decision is never automatic'

    Set-Pending $taskPath @('(sin pendiente)')
    $closed = Next
    Check ($closed.state -eq 'listo' -and $closed.kind -eq 'deliver') 'closing the task returns to entregar'

    & $harpe receipts --dir $receiptsDir check --repo $RepoRoot `
        --config $failingConfig --path $relativeCandidate | ConvertFrom-Json | Out-Null
    Check ($LASTEXITCODE -eq 0) 'a failing check still writes its receipt'
    $failed = Next
    Check ($failed.state -like 'necesita*' -and $failed.kind -eq 'decide') 'a failed receipt names decidir'

    $before = (Get-ChildItem -Path $dir -Recurse -File | ForEach-Object { $_.FullName }) -join '|'
    Next | Out-Null
    $after = (Get-ChildItem -Path $dir -Recurse -File | ForEach-Object { $_.FullName }) -join '|'
    Check ($before -eq $after) 'deriving the next step never writes files'

    $help = & $harpe workflow --help 2>$null | Out-String
    Check ($LASTEXITCODE -eq 0 -and $help -match 'next') 'harpe workflow --help exposes next'
    & $harpe workflow next --help 2>$null | Out-Null
    Check ($LASTEXITCODE -eq 0) 'harpe workflow next --help'
} finally {
    if (Test-Path $work) { Remove-Item -Path $work -Recurse -Force }
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'WORKFLOW NEXT CHECK OK'
exit 0
