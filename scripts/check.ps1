param(
    [switch]$NoBuild
)

# Runs the standard verification before manual testing.
. (Join-Path $PSScriptRoot 'lib.ps1')

$script:failures = 0
function Check {
    param([int]$Code, [string]$Label)
    if ($Code -eq 0) {
        Write-Host "  OK  $Label"
    } else {
        Write-Host "FAIL  $Label (exit $Code)"
        $script:failures++
    }
}

Push-Location $RepoRoot
try {
    & cargo test --workspace
    Check $LASTEXITCODE 'cargo test --workspace'

    & cargo clippy --workspace --all-targets -- -D warnings
    Check $LASTEXITCODE 'cargo clippy --workspace --all-targets'

    if (-not $NoBuild) {
        & cargo build --release
        Check $LASTEXITCODE 'cargo build --release'
    }
} finally {
    Pop-Location
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'CHECK OK'
exit 0
