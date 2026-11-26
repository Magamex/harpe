param(
    [string[]]$Command = @('cmd.exe', '/c', 'opencode'),
    [string]$Pipe,
    [int]$Cols = 0,
    [int]$Rows = 0,
    [switch]$Rebuild
)

# Creates a session and saves its id in target/harpe-last-id.
. (Join-Path $PSScriptRoot 'lib.ps1')

# Accept both -Command cmd.exe /c opencode and
# -Command 'cmd.exe /c opencode'. The CLI needs one argument per token.
if ($Command.Count -eq 1 -and $Command[0] -match '\s') {
    $Command = @(Split-CommandLine $Command[0])
}
if (-not $Command -or $Command.Count -eq 0) { throw 'command is empty' }

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$pipe = Resolve-Pipe $Pipe
$arguments = @('server', 'new', '--pipe', $pipe)
if ($Cols -gt 0) { $arguments += @('--cols', $Cols) }
if ($Rows -gt 0) { $arguments += @('--rows', $Rows) }
$arguments += @('--')
$arguments += $Command

$json = & $harpe @arguments
if ($LASTEXITCODE -ne 0) { throw 'session.create failed' }

$info = $json | ConvertFrom-Json
if (-not $info.id) { throw "unexpected response: $json" }
Set-LastId $info.id
Write-Host "session created: $($info.id)"
Write-Host $json
