# Prueba 1: continuous real use against a private OpenCode PTY.
# The probe binary drives Harpe's own emulator, input translation and renderer;
# this wrapper only starts it, samples the daemon working set and publishes a
# bounded table. It does not claim visual review: a human still has to do that.
# Nothing is installed, the default daemon is untouched, and no prompt, screen
# content or credential reaches the fixture.
param(
    [int]$Minutes = 10,
    [string]$HarpeExe = '',
    [string]$OpenCodeExe = '',
    [switch]$Rebuild
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = if ($HarpeExe) { (Resolve-Path $HarpeExe).Path } else { Get-Binary 'harpe' -Rebuild:$Rebuild }
if ($OpenCodeExe) {
    $opencode = (Resolve-Path $OpenCodeExe).Path
} else {
    $found = Get-Command 'opencode' -All -ErrorAction SilentlyContinue | Where-Object {
        $_.CommandType -eq 'Application' -and $_.Source -notlike '*.ps1'
    } | Select-Object -First 1
    if (-not $found) { throw 'no se encontró opencode; pasa -OpenCodeExe con la ruta' }
    $opencode = $found.Source
}

$debugDir = if ($env:CARGO_TARGET_DIR) { Join-Path $env:CARGO_TARGET_DIR 'debug' } else { Join-Path $TargetDir 'debug' }
$probeExe = Join-Path $debugDir 'examples/prueba1_probe.exe'
Push-Location $RepoRoot
try {
    $code = Invoke-Cargo @('build', '-p', 'harpe-client', '--example', 'prueba1_probe')
    if ($code -ne 0) { throw 'no se pudo compilar el ejemplo de la Prueba 1' }
} finally { Pop-Location }
if (-not (Test-Path $probeExe)) { throw "no apareció $probeExe" }

$suffix = [guid]::NewGuid().ToString('N').Substring(0, 8)
$pipe = "\\.\pipe\harpe-prueba1-$suffix"
$runDir = Join-Path $TargetDir "prueba1-$suffix"
New-Item -ItemType Directory -Force -Path $runDir | Out-Null
$daemonLog = Join-Path $runDir 'daemon.log'
$probeOut = Join-Path $runDir 'probe.err'
$probeJson = Join-Path $runDir 'probe.json'
$daemon = $null
$probe = $null

try {
    $daemon = Start-Process -FilePath $harpe -ArgumentList @('server', 'serve', '--pipe', $pipe) `
        -PassThru -WindowStyle Hidden -RedirectStandardError $daemonLog
    if (-not (Wait-Daemon $harpe $pipe)) { throw "el daemon no respondió en $pipe; revisa $daemonLog" }

    $created = & $harpe server new --pipe $pipe --cols 100 --rows 35 -- $opencode --standalone
    if ($LASTEXITCODE -ne 0) { throw 'no se pudo crear la sesión de OpenCode' }
    $id = [string]($created | ConvertFrom-Json).id
    if (-not $id) { throw "la sesión no tiene id: $created" }
    Write-Host "sesión real de OpenCode: $id en $pipe"

    $probe = Start-Process -FilePath $probeExe `
        -ArgumentList @('--pipe', $pipe, '--id', $id, '--minutes', "$Minutes", '--out', $probeJson) `
        -PassThru -WindowStyle Hidden -RedirectStandardError $probeOut

    $wsSamples = @()
    while (-not $probe.HasExited) {
        if ($daemon.HasExited) { throw 'el daemon salió durante la prueba' }
        if ($probe -and $probe.HasExited) { break }
        $wsSamples += [math]::Round($daemon.WorkingSet64 / 1MB, 1)
        if ($wsSamples.Count % 4 -eq 1) {
            Write-Host ("sample {0}: ws={1}MB" -f $wsSamples.Count, $wsSamples[-1])
        }
        Start-Sleep -Seconds 30
    }
    $probe.WaitForExit()
    if (-not (Test-Path $probeJson)) { throw "la sonda no escribió $probeJson; revisa $probeOut" }
    $report = Get-Content $probeJson -Raw | ConvertFrom-Json

    if ($wsSamples.Count -lt 2) { throw 'no hubo suficientes muestras de memoria' }
    $wsMin = ($wsSamples | Measure-Object -Minimum).Minimum
    $wsMax = ($wsSamples | Measure-Object -Maximum).Maximum
    $wsFirst = $wsSamples[0]
    $wsLast = $wsSamples[-1]

    $report | Add-Member -NotePropertyName 'memory_mb' -NotePropertyValue ([ordered]@{
        first = $wsFirst
        last = $wsLast
        min = $wsMin
        max = $wsMax
    })

    $verdict = [string]$report.verdict
    if ($verdict -ne 'PRUEBA1_PROBE OK') { throw "veredicto de la sonda: $verdict" }

    $path = Join-Path $RepoRoot 'crates/harpe-server/fixtures/prueba1_emulation.json'
    $json = ($report | ConvertTo-Json -Depth 20) + "`n"
    [System.IO.File]::WriteAllText($path, $json, (New-Object System.Text.UTF8Encoding($false)))
    Write-Host "tabla escrita en $path"
    Write-Host 'PRUEBA1 PROBE OK; revisión visual humana pendiente'
} finally {
    if ($probe -and -not $probe.HasExited) { $probe.Kill() }
    if ($daemon -and -not $daemon.HasExited) {
        try {
            & $harpe server shutdown --pipe $pipe 2>$null | Out-Null
            if (-not $daemon.WaitForExit(3000)) { $daemon.Kill() }
        } catch {
            if (-not $daemon.HasExited) { $daemon.Kill() }
        }
    }
    if ($daemon) { $daemon.Dispose() }
}
