param(
    [switch]$Rebuild
)

# Non-interactive check for the deterministic step shown in the sidebar. The
# rendering itself is covered by ratatui TestBackend contracts; this script
# checks that the shared derivation feeding the sidebar stays coherent with
# `workflow state`, honours the panel profile and never executes or writes.
# Everything stays under target/. No daemon, model, commit or global config.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$work = Join-Path $TargetDir "sidebar-step-check-$suffix"
$dir = Join-Path $work 'harpe'
$tasksDir = Join-Path $dir 'tasks'
$receiptsDir = Join-Path $dir 'receipts'
$config = Join-Path $work 'checks.json'
$candidate = Join-Path $work 'candidate.txt'
$relativeCandidate = "target/sidebar-step-check-$suffix/candidate.txt"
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

function Next {
    param([string]$Panel)
    if ($Panel) {
        & $harpe workflow --dir $dir next --panel $Panel | ConvertFrom-Json
    } else {
        & $harpe workflow --dir $dir next | ConvertFrom-Json
    }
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
    Write-Host "sidebar step check on $dir"

    $passing = @'
{
  "checks": [
    { "name": "saludo", "command": ["cmd.exe", "/c", "echo recibo-ok"] }
  ],
  "findings": []
}
'@
    [System.IO.File]::WriteAllText($config, $passing)

    $workingState = State
    $workingStep = Next
    Check ($LASTEXITCODE -eq 0) 'workflow state derives without writing'
    Check ($workingStep.state -eq $workingState.state -and $workingStep.rule -eq $workingState.rule) 'the step uses the very same state and rule'
    Check ($workingStep.kind -eq 'continue' -and $workingStep.label -eq 'continuar') 'no evidence names continuar'
    Check ($workingStep.automatic -eq $false -and $workingStep.human_decision -eq $false) 'a step is never automatic'

    & $harpe receipts --dir $receiptsDir check --repo $RepoRoot `
        --config $config --path $relativeCandidate | ConvertFrom-Json | Out-Null
    Check ($LASTEXITCODE -eq 0) 'a passing receipt can be created'
    $readyState = State
    $readyStep = Next
    Check ($readyStep.state -eq $readyState.state -and $readyStep.kind -eq 'deliver') 'ready evidence names entregar'
    Check ($readyStep.label -eq 'entregar' -and $readyStep.human_decision -eq $true) 'entregar is a human step'
    Check ($readyStep.command -eq 'git status --short') 'the suggested command is read-only'

    $plan = & $harpe tasks --dir $tasksDir plan --title 'Migrar esquema' `
        --understanding unclear --risk low --spec 'Hay que decidir el formato.' | ConvertFrom-Json
    $taskPath = Join-Path $tasksDir ($plan.id + '.md')
    & $harpe tasks --dir $tasksDir update $plan.id --pending 'Falta cerrar el esquema' | Out-Null
    Check ($LASTEXITCODE -eq 0) 'an open task can be written'
    $verifyStep = Next
    Check ($verifyStep.state -eq 'verificando' -and $verifyStep.kind -eq 'verify') 'an open task with evidence names verificar'
    Check ($verifyStep.label -eq 'verificar' -and $verifyStep.human_decision -eq $false) 'verificar is not a human decision'

    Set-Pending $taskPath @('decision: should we accept the rollback?')
    $decideStep = Next
    Check ($decideStep.state -like 'necesita*' -and $decideStep.kind -eq 'decide') 'an explicit ask names decidir'
    Check ($decideStep.label -eq 'decidir' -and $decideStep.human_decision -eq $true) 'decidir is a human decision'
    Check ($decideStep.prompt.Length -le 600 -and $decideStep.prompt -match 'dato, no') 'the prompt stays bounded and marks data'

    [System.IO.File]::WriteAllText(
        (Join-Path $dir 'profile.json'),
        '{"schema":"harpe-profile/v1","project":"equilibrado","panels":{"s1":"off"}}'
    )
    $bypassed = Next -Panel 's1'
    Check ($bypassed.state -eq 'trabajando' -and $bypassed.kind -eq 'continue') 'a bypassed panel falls back to continuar'
    Check ($bypassed.profile -eq 'off' -and $bypassed.automatic -eq $false) 'the fallback stays non-automatic and labeled off'
    $inherited = Next -Panel 's2'
    Check ($inherited.kind -eq 'decide') 'a panel without override keeps the file evidence'

    $before = (Get-ChildItem -Path $dir -Recurse -File | ForEach-Object { $_.FullName }) -join '|'
    Next | Out-Null
    Next -Panel 's1' | Out-Null
    $after = (Get-ChildItem -Path $dir -Recurse -File | ForEach-Object { $_.FullName }) -join '|'
    Check ($before -eq $after) 'deriving the step never writes files'

    $help = & $harpe workflow --help 2>$null | Out-String
    Check ($LASTEXITCODE -eq 0 -and $help -match 'next') 'harpe workflow --help exposes next'
} finally {
    if (Test-Path $work) { Remove-Item -Path $work -Recurse -Force }
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'SIDEBAR STEP CHECK OK'
exit 0
