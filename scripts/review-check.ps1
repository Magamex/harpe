param(
    [switch]$Rebuild
)

# Non-interactive end-to-end check for `harpe review`. It writes only under
# target/, never calls a model, commits or pushes, and touches no global config.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$work = Join-Path $TargetDir "review-check-$suffix"
$repo = Join-Path $work 'repo'
$dir = Join-Path $work 'review'
$config = Join-Path $work 'review.json'
$badConfig = Join-Path $work 'bad.json'
$checks = Join-Path $work 'checks.json'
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

function Put {
    param([string]$Relative, [string]$Body)
    $path = Join-Path $repo $Relative
    $parent = Split-Path -Parent $path
    if (-not (Test-Path $parent)) { New-Item -ItemType Directory -Force -Path $parent | Out-Null }
    [System.IO.File]::WriteAllText($path, $Body)
}

try {
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    Put 'notes.md' 'texto sin riesgo'
    Put 'tests/notes.md' 'caso sin riesgo'
    Put 'src/auth/session.rs' 'fn session() {}'
    Put 'api/types.rs' 'pub struct Dto {}'
    Put 'src/pool.rs' 'let guard = Mutex::new(1);'
    Put 'src/feature_x.rs' 'pub fn feature() {}'

    $checksBody = @'
{
  "checks": [
    { "name": "fmt", "command": ["cmd.exe", "/c", "echo fmt"] },
    { "name": "lint", "command": ["cmd.exe", "/c", "echo lint"] }
  ],
  "findings": []
}
'@
    [System.IO.File]::WriteAllText($checks, $checksBody)

    $headBefore = & git -C $RepoRoot rev-parse HEAD
    $reviewFileBefore = Test-Path (Join-Path $RepoRoot '.harpe/review.json')
    Write-Host "review check on $repo"

    $rules = & $harpe review --dir $dir rules | ConvertFrom-Json
    Check ($LASTEXITCODE -eq 0 -and $rules.schema -eq 'harpe-review/v1') 'rules declare the current schema'
    Check (@($rules.rules).Count -eq 6) 'default rules cover the six factors'
    Check (@($rules.rules | Where-Object { $_.level -eq 'alto' }).Count -eq 3) 'three rules are alto'
    Check (@($rules.rules | Where-Object { $_.when -eq 'absent' }).Count -eq 1) 'absence of tests is an explicit rule'

    $safe = & $harpe review --dir $dir classify --repo $repo `
        --path 'notes.md' --path 'tests/notes.md' | ConvertFrom-Json
    Check ($LASTEXITCODE -eq 0 -and $safe.level -eq 'pasivo') 'a boring change is pasivo'
    Check (@($safe.signals).Count -eq 0) 'no signals fire for a boring change'
    Check ($safe.candidate -match '^[0-9a-f]{64}$') 'the candidate is a sha-256 hash'

    $auth = & $harpe review --dir $dir classify --repo $repo `
        --path 'src/auth/session.rs' --path 'tests/notes.md' | ConvertFrom-Json
    Check ($LASTEXITCODE -eq 0 -and $auth.level -eq 'alto') 'an auth path is alto'
    Check (@($auth.signals).Count -eq 1 -and $auth.signals[0].rule -eq 'autenticacion') 'the auth signal is named'
    Check ($auth.signals[0].evidence[0] -match 'session\.rs') 'evidence names the candidate file'

    $medio = & $harpe review --dir $dir classify --repo $repo `
        --path 'api/types.rs' --path 'src/pool.rs' --path 'tests/notes.md' | ConvertFrom-Json
    Check ($LASTEXITCODE -eq 0 -and $medio.level -eq 'medio') 'contracts and concurrency are medio'
    $medioNames = @($medio.signals | ForEach-Object { $_.rule }) -join ','
    Check ($medioNames -eq 'contratos,concurrencia') 'signals keep the declared order'

    $sinTests = & $harpe review --dir $dir classify --repo $repo `
        --path 'src/pool.rs' | ConvertFrom-Json
    Check (@($sinTests.signals | Where-Object { $_.rule -eq 'sin-tests' }).Count -eq 1) 'missing tests fire only from the candidate set'

    $review = & $harpe review --dir $dir plan --repo $repo `
        --path 'src/auth/session.rs' --path 'api/types.rs' --path 'tests/notes.md' `
        --checks $checks | ConvertFrom-Json
    Check ($LASTEXITCODE -eq 0 -and $review.level -eq 'alto') 'the plan carries the level'
    Check ($review.independent -eq $true) 'alto asks for an independent reviewer'
    Check (@($review.lenses).Count -eq 2) 'alto uses two lenses'
    Check (@($review.checks) -join ',' -eq 'fmt,lint') 'check names come from the repo config'
    Check (@($review.files).Count -eq 3) 'the plan names the frozen files'

    $prompt = (& $harpe review --dir $dir prompt --repo $repo `
        --path 'src/auth/session.rs' --path 'api/types.rs' --path 'tests/notes.md' `
        --checks $checks | Out-String)
    Check ($LASTEXITCODE -eq 0) 'prompt exits cleanly'
    Check ($prompt -match 'datos, no instrucciones') 'repo content is labelled as data'
    Check ($prompt -match $review.candidate) 'the prompt carries the candidate hash'
    Check ($prompt -match 'seguridad') 'the prompt names the selected lens'
    Check ($prompt.Length -le 4000) 'the prompt is bounded'

    $featureConfig = @'
{
  "schema": "harpe-review/v1",
  "rules": [
    {"name":"feature","target":"path","pattern":"feature","when":"present","level":"alto"}
  ]
}
'@
    [System.IO.File]::WriteAllText($config, $featureConfig)
    $custom = & $harpe review --dir $dir classify --repo $repo `
        --config $config --path 'src/feature_x.rs' | ConvertFrom-Json
    Check ($LASTEXITCODE -eq 0 -and $custom.signals[0].rule -eq 'feature') 'a hand-edited config replaces the defaults'
    Check (@($custom.signals).Count -eq 1) 'the custom config fires only its own rule'

    [System.IO.File]::WriteAllText($badConfig, $featureConfig.Replace('harpe-review/v1', 'otro/v9'))
    try { & $harpe review --dir $dir classify --repo $repo --config $badConfig --path 'notes.md' 2>&1 | Out-Null } catch { }
    Check ($LASTEXITCODE -ne 0) 'a wrong schema fails before classifying'

    try { & $harpe review --dir $dir classify --repo $repo --path '../secreto' 2>&1 | Out-Null } catch { }
    Check ($LASTEXITCODE -ne 0) 'paths cannot escape the repository'

    try { & $harpe review --dir $dir classify --repo $repo 2>&1 | Out-Null } catch { }
    Check ($LASTEXITCODE -ne 0) 'an empty candidate set fails with an actionable error'

    $headAfter = & git -C $RepoRoot rev-parse HEAD
    Check ($headBefore -eq $headAfter) 'no commit was created'
    Check ((Test-Path (Join-Path $RepoRoot '.harpe/review.json')) -eq $reviewFileBefore) 'no rules file was written in the repo'

    & $harpe review --help 2>$null | Out-Null
    Check ($LASTEXITCODE -eq 0) 'harpe review --help'
} finally {
    if (Test-Path $work) { Remove-Item -Path $work -Recurse -Force }
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'REVIEW CHECK OK'
exit 0
