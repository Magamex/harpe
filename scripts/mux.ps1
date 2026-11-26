param(
    [string]$Pipe,
    [string]$Layout = 'even-horizontal',
    [string]$Prefix = 'ctrl-b',
    [int]$Fps = 60,
    [switch]$Rebuild,
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$Ids = @()
)

# Opens the multiplexor. Without -Ids it attaches every live daemon session.
. (Join-Path $PSScriptRoot 'lib.ps1')

# Defensive: `-Ids a b` can bind b to -Pipe in Windows PowerShell.
if ($Pipe -match '^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-') {
    $Ids = @($Ids) + $Pipe
    $Pipe = $null
}

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$pipe = Resolve-Pipe $Pipe
Assert-Daemon $harpe $pipe
$arguments = @('mux', '--pipe', $pipe, '--layout', $Layout, '--prefix', $Prefix, '--fps', $Fps)
$arguments += $Ids

& $harpe @arguments
if ($LASTEXITCODE -ne 0) { throw 'harpe mux exited with error' }
