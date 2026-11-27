param(
    [switch]$Rebuild
)

# Non-interactive end-to-end check for the deterministic workflow states.
# It writes only under target/, never commits, pushes, touches the daemon or
# reads global config. Task and receipt files are edited like a person would.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$work = Join-Path $TargetDir "workflow-check-$suffix"
$dir = Join-Path $work 'harpe'
$tasksDir = Join-Path $dir 'tasks'
$receiptsDir = Join-Path $dir 'receipts'
$config = Join-Path $work 'checks.json'
$failingConfig = Join-Path $work 'failing.json'
$candidate = Join-Path $work 'candidate.txt'
$relativeCandidate = "target/workflow-check-$suffix/candidate.txt"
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

function State {
    & $harpe workflow --dir $dir state | ConvertFrom-Json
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
    Write-Host "workflow check on $dir"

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

    $empty = State
    Check ($LASTEXITCODE -eq 0 -and $empty.state -eq 'trabajando' -and $empty.rule -eq 'working') 'no files means trabajando'
    Check ($empty.open_tasks -eq 0 -and $empty.decision_pending -eq $false) 'missing directories are not errors'

    & $harpe receipts --dir $receiptsDir check --repo $RepoRoot `
        --config $config --path $relativeCandidate | ConvertFrom-Json | Out-Null
    Check ($LASTEXITCODE -eq 0) 'a passing receipt can be created'
    $ready = State
    Check ($ready.state -eq 'listo' -and $ready.rule -eq 'ready') 'passing evidence without tasks means listo'

    $plan = & $harpe tasks --dir $tasksDir plan --title 'Migrar esquema' `
        --understanding unclear --risk low --spec 'Hay que decidir el formato.' | ConvertFrom-Json
    $taskPath = Join-Path $tasksDir ($plan.id + '.md')
    Check (Test-Path $taskPath) 'a large task is a plain markdown file'
    & $harpe tasks --dir $tasksDir update $plan.id --pending 'Falta cerrar el esquema' | Out-Null
    Check ($LASTEXITCODE -eq 0) 'a pending line can be appended by hand or CLI'
    $verifying = State
    Check ($verifying.open_tasks -eq 1) 'a hand-editable task counts as an open task'
    Check ($verifying.state -eq 'verificando' -and $verifying.rule -eq 'verifying') 'an open task with evidence means verificando'

    Set-Pending $taskPath @('decision: should we accept the rollback?')
    $decision = State
    Check ($decision.decision_pending -eq $true) 'a hand-written decision line is visible with no index'
    Check ($decision.state -like 'necesita*' -and $decision.rule -eq 'decision_pending') 'an explicit ask means necesita decision'

    Set-Pending $taskPath @('(sin pendiente)')
    $closed = State
    Check ($closed.open_tasks -eq 0) 'editing the file closes the task without a command'
    Check ($closed.state -eq 'listo' -and $closed.rule -eq 'ready') 'closing the task returns to listo'

    & $harpe receipts --dir $receiptsDir check --repo $RepoRoot `
        --config $failingConfig --path $relativeCandidate | ConvertFrom-Json | Out-Null
    Check ($LASTEXITCODE -eq 0) 'a failing check still writes its receipt'
    $failed = State
    Check ($failed.latest_receipt_verdict -eq 'fallo') 'the latest receipt is the last one written'
    Check ($failed.state -like 'necesita*' -and $failed.rule -eq 'failed_receipt') 'a failed receipt means necesita decision'

    $before = (Get-ChildItem -Path $dir -Recurse -File | ForEach-Object { $_.FullName }) -join '|'
    State | Out-Null
    $after = (Get-ChildItem -Path $dir -Recurse -File | ForEach-Object { $_.FullName }) -join '|'
    Check ($before -eq $after) 'deriving the state never writes files'

    & $harpe agents --help 2>$null | Out-Null
    Check ($LASTEXITCODE -eq 0) 'harpe agents --help'
    $help = & $harpe agents --help 2>$null | Out-String
    Check ($help -match '--workflow-dir') 'the sidebar can point at another workflow directory'

    & $harpe workflow --help 2>$null | Out-Null
    Check ($LASTEXITCODE -eq 0) 'harpe workflow --help'
    & $harpe workflow state --help 2>$null | Out-Null
    Check ($LASTEXITCODE -eq 0) 'harpe workflow state --help'
} finally {
    if (Test-Path $work) { Remove-Item -Path $work -Recurse -Force }
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'WORKFLOW CHECK OK'
exit 0
