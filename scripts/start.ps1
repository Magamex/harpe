param(
    [string]$Pipe,
    [switch]$Rebuild,
    [switch]$Force
)

# Starts harped in the background and waits until the pipe responds.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harped = Get-Binary 'harped' -Rebuild:$Rebuild
$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$pipe = Resolve-Pipe $Pipe

if (Test-Daemon $harpe $pipe) {
    if (-not $Force) {
        Write-Host "daemon already running on $pipe"
        exit 0
    }
    Write-Host 'restarting existing daemon...'
    & $harpe server shutdown --pipe $pipe | Out-Null
    Start-Sleep -Milliseconds 300
}

New-Item -ItemType Directory -Force -Path $TargetDir | Out-Null
$proc = Start-Process -FilePath $harped `
    -ArgumentList @('serve', '--pipe', $pipe) `
    -PassThru -WindowStyle Hidden `
    -RedirectStandardError $LogFile
Set-Content -Path $PidFile -Value $proc.Id -NoNewline

if (-not (Wait-Daemon $harpe $pipe)) {
    throw "daemon did not respond on $pipe; check $LogFile"
}
Write-Host "daemon ready on $pipe (pid $($proc.Id), log $LogFile)"
