param(
    [string]$Id,
    [string]$Pipe,
    [int]$Cols = 0,
    [int]$Rows = 0,
    [int]$Fps = 60,
    [switch]$Rebuild
)

# Attaches the interactive viewer. Without -Id it uses the last session from new.ps1.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$pipe = Resolve-Pipe $Pipe
$sessionId = if ($Id) { $Id } else { Get-LastId }
$arguments = @('server', 'attach', '--pipe', $pipe, $sessionId, '--fps', $Fps)
if ($Cols -gt 0) { $arguments += @('--cols', $Cols) }
if ($Rows -gt 0) { $arguments += @('--rows', $Rows) }

& $harpe @arguments
if ($LASTEXITCODE -ne 0) { throw 'attach exited with error' }
