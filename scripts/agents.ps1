param(
    [string]$Pipe,
    [int]$IntervalMs = 250,
    [switch]$Rebuild
)

# Opens the agent view (states, notifications and bounded resources).
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$pipe = Resolve-Pipe $Pipe
Assert-Daemon $harpe $pipe

& $harpe agents --pipe $pipe --interval-ms $IntervalMs
if ($LASTEXITCODE -ne 0) { throw 'harpe agents exited with error' }
