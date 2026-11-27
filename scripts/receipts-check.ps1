param(
    [switch]$Rebuild
)

# Non-interactive end-to-end check for `harpe receipts`. It writes only under
# target/, never commits, pushes, touches the daemon or reads global config.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$work = Join-Path $TargetDir "receipts-check-$suffix"
$dir = Join-Path $work 'receipts'
$config = Join-Path $work 'checks.json'
$failingConfig = Join-Path $work 'failing.json'
$candidate = Join-Path $work 'candidate.txt'
$relativeCandidate = "target/receipts-check-$suffix/candidate.txt"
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

try {
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    Set-Content -Path $candidate -Value 'version-1' -Encoding ASCII
    Write-Host "receipts check on $dir"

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
    { "name": "falla", "command": ["cmd.exe", "/c", "echo error[E1234]: problema & exit 3"] }
  ],
  "findings": ["error["]
}
'@
    [System.IO.File]::WriteAllText($failingConfig, $failing)

    $headBefore = & git -C $RepoRoot rev-parse HEAD

    $created = & $harpe receipts --dir $dir check --repo $RepoRoot `
        --config $config --path $relativeCandidate | ConvertFrom-Json
    Check ($LASTEXITCODE -eq 0 -and $created.verdict -eq 'ok') 'passing receipt is ok'
    Check ($created.candidate -match '^[0-9a-f]{64}$') 'candidate is a sha-256 hash'
    Check (@($created.checks).Count -eq 1 -and $created.checks[0].exit_code -eq 0) 'check exit code is recorded'
    Check ($created.checks[0].output -match 'recibo-ok') 'check output is recorded'
    Check ($created.passed -eq 1 -and $created.failed -eq 0) 'counters are recorded'
    Check (Test-Path (Join-Path $dir ($created.id + '.json'))) 'receipt is a plain json file'

    $bad = & $harpe receipts --dir $dir check --repo $RepoRoot `
        --config $failingConfig --path $relativeCandidate | ConvertFrom-Json
    Check ($LASTEXITCODE -eq 0 -and $bad.verdict -eq 'fallo') 'failing receipt is fallo'
    Check ($bad.failed -eq 1 -and $bad.checks[0].exit_code -eq 3) 'failure exit code is recorded'
    Check (@($bad.checks[0].findings).Count -eq 1) 'findings are extracted from output'
    Check ($bad.checks[0].findings[0] -match 'error\[E1234\]') 'finding keeps the original text'

    Set-Content -Path $candidate -Value 'version-2' -Encoding ASCII
    $changed = & $harpe receipts --dir $dir check --repo $RepoRoot `
        --config $config --path $relativeCandidate | ConvertFrom-Json
    Check ($LASTEXITCODE -eq 0 -and $changed.candidate -ne $created.candidate) 'candidate hash changes with the files'

    $listed = & $harpe receipts --dir $dir list | ConvertFrom-Json
    Check (@($listed).Count -eq 3) 'receipts can be listed without an index'
    $shown = & $harpe receipts --dir $dir show $created.id | ConvertFrom-Json
    Check ($LASTEXITCODE -eq 0 -and $shown.candidate -eq $created.candidate) 'a receipt can be shown by id'

    try { & $harpe receipts --dir $dir show '../secreto' 2>&1 | Out-Null } catch { }
    Check ($LASTEXITCODE -ne 0) 'ids cannot escape the receipt directory'

    try {
        & $harpe receipts --dir $dir check --repo $RepoRoot `
            --config (Join-Path $work 'no-existe.json') --path $relativeCandidate 2>&1 | Out-Null
    } catch { }
    Check ($LASTEXITCODE -ne 0) 'a missing config fails with an actionable error'

    $headAfter = & git -C $RepoRoot rev-parse HEAD
    Check ($headBefore -eq $headAfter) 'no commit was created'

    & $harpe receipts --help 2>$null | Out-Null
    Check ($LASTEXITCODE -eq 0) 'harpe receipts --help'
} finally {
    if (Test-Path $work) { Remove-Item -Path $work -Recurse -Force }
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'RECEIPTS CHECK OK'
exit 0
