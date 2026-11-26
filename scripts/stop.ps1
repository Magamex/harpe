param(
    [string]$Pipe,
    [switch]$Rebuild
)

# Shuts the daemon down gracefully.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$pipe = Resolve-Pipe $Pipe

if (-not (Test-Daemon $harpe $pipe)) {
    Write-Host "no daemon responding on $pipe"
    exit 0
}
& $harpe server shutdown --pipe $pipe
if ($LASTEXITCODE -ne 0) { throw 'shutdown failed' }
if (Test-Path $PidFile) { Remove-Item $PidFile -Force }
Write-Host "daemon stopped on $pipe"
