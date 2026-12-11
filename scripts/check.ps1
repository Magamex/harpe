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
    Check (Invoke-Cargo @('test', '--workspace')) 'cargo test --workspace'

    Check (Invoke-Cargo @('clippy', '--workspace', '--all-targets', '--', '-D', 'warnings')) 'cargo clippy --workspace --all-targets'

    Check (Invoke-Node @('scripts/avisos-queue.mjs')) 'node scripts/avisos-queue.mjs'

    if (-not $NoBuild) {
        Check (Invoke-Cargo @('build', '--release')) 'cargo build --release'
    }
} finally {
    Pop-Location
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'CHECK OK'
exit 0
