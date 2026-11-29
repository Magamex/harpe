param([string]$Source)

# Local, project-scoped hook recorder for Harpe's Prueba 6 probe.
# It appends a bounded observation to events.jsonl next to this script.
# It never records prompts, transcripts, tokens, file contents or secrets.
$raw = [Console]::In.ReadToEnd()
$event = $null
try { $event = $raw | ConvertFrom-Json } catch { $event = $null }

$record = [ordered]@{
    timestamp  = [DateTimeOffset]::UtcNow.ToString('o')
    source     = [string]$Source
    event      = [string]$event.hook_event_name
    session_id = [string]$event.session_id
    pane_id    = [string]$env:HARPE_PANE_ID
    status     = [string]$event.status
    reason     = [string]$event.reason
}
$log = Join-Path $PSScriptRoot 'events.jsonl'
$line = ConvertTo-Json -InputObject $record -Compress
[System.IO.File]::AppendAllText(
    $log,
    $line + "`n",
    (New-Object System.Text.UTF8Encoding($false))
)
exit 0
