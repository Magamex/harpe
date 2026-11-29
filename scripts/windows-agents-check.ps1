# Prueba 4: verifica en Windows los tres agentes sobre ConPTY y ConHost.
# Arranca un daemon privado, crea una sesión real por agente, mide salida en
# reposo, resize y respuesta causal al teclado, y publica una tabla acotada.
# No instala nada, no toca la pipe por defecto y no usa credenciales de modelo.
param(
    [string]$HarpeExe = '',
    [string]$ClaudeExe = '',
    [string]$CodexExe = '',
    [string]$OpenCodeExe = '',
    [switch]$Rebuild
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = if ($HarpeExe) { (Resolve-Path $HarpeExe).Path } else { Get-Binary 'harpe' -Rebuild:$Rebuild }

function Get-AgentExe {
    param([string]$Name, [string]$Override)
    if ($Override) { return (Resolve-Path $Override).Path }
    $found = Get-Command $Name -All -ErrorAction SilentlyContinue | Where-Object {
        $_.CommandType -eq 'Application' -and $_.Source -notlike '*.ps1'
    } | Select-Object -First 1
    if (-not $found) { throw "no se encontró $Name; pasa -${Name}Exe con la ruta" }
    return $found.Source
}

function Get-AgentVersion {
    param([string]$Exe)
    foreach ($args in @(@('--version'), @('-v'), @('version'))) {
        try {
            $text = (& $Exe @args 2>&1 | Out-String).Trim()
            if ($LASTEXITCODE -eq 0 -and $text) {
                $line = ($text -split "`r?`n" | Where-Object { $_.Trim() } | Select-Object -First 1).Trim()
                if ($line.Length -gt 160) { $line = $line.Substring(0, 160) }
                return $line
            }
        } catch { }
    }
    return 'desconocida'
}

$agents = @(
    @{ name = 'claude'; exe = (Get-AgentExe 'claude' $ClaudeExe) },
    @{ name = 'codex'; exe = (Get-AgentExe 'codex' $CodexExe) },
    @{ name = 'opencode'; exe = (Get-AgentExe 'opencode' $OpenCodeExe) }
)

$suffix = [guid]::NewGuid().ToString('N').Substring(0, 8)
$pipe = "\\.\pipe\harpe-prueba4-$suffix"
$pipeName = $pipe -replace '^\\\\\.\\pipe\\', ''
$probeDir = Join-Path $TargetDir "prueba4-$suffix"
New-Item -ItemType Directory -Force -Path $probeDir | Out-Null
$daemonLog = Join-Path $probeDir 'daemon.log'
$daemon = Start-Process -FilePath $harpe -ArgumentList @('server', 'serve', '--pipe', $pipe) `
    -PassThru -WindowStyle Hidden -RedirectStandardError $daemonLog

function Stop-Daemon {
    if ($daemon -and -not $daemon.HasExited) {
        & $harpe server shutdown --pipe $pipe 2>$null | Out-Null
        if (-not $daemon.WaitForExit(2000)) { $daemon.Kill() }
    }
    $daemon.Dispose()
}

function New-Rpc {
    $client = New-Object System.IO.Pipes.NamedPipeClientStream('.', $pipeName, [System.IO.Pipes.PipeDirection]::InOut)
    $client.Connect(5000)
    $writer = New-Object System.IO.StreamWriter($client, (New-Object System.Text.UTF8Encoding($false)))
    $writer.AutoFlush = $true
    $reader = New-Object System.IO.StreamReader($client, (New-Object System.Text.UTF8Encoding($false)))
    return @{ client = $client; writer = $writer; reader = $reader }
}

function Send-Rpc {
    param($Rpc, [hashtable]$Message)
    $json = ConvertTo-Json -InputObject $Message -Compress -Depth 20
    $Rpc.writer.WriteLine($json)
    $line = $Rpc.reader.ReadLine()
    if ($null -eq $line) { throw "sin respuesta del daemon para $($Message.method)$($Message.event)" }
    return ($line | ConvertFrom-Json)
}

function Close-Rpc {
    param($Rpc)
    $Rpc.writer.Dispose(); $Rpc.reader.Dispose(); $Rpc.client.Dispose()
}

function Wait-Quiet {
    param($Rpc, [string]$Id, [int]$SettleMs, [int]$MaxIterations = 40)
    Start-Sleep -Milliseconds $SettleMs
    $last = -1
    $stable = 0
    for ($i = 0; $i -lt $MaxIterations; $i++) {
        Start-Sleep -Milliseconds 300
        $stats = Send-Rpc $Rpc @{ method = 'session.stats'; params = @{ id = $Id } }
        if ($stats.bytes -eq $last) { $stable++ } else { $stable = 0; $last = [int]$stats.bytes }
        if ($stable -ge 3) { return $last }
    }
    throw "la salida de $Id no quedó en reposo"
}

try {
    New-Item -ItemType Directory -Force -Path $TargetDir | Out-Null
    $rpc = New-Rpc
    $rows = @{}
    foreach ($agent in $agents) {
        Write-Host "probando $($agent.name) con $($agent.exe)"
        $command = @($agent.exe)
        if ($agent.name -eq 'opencode') { $command += '--standalone' }
        $dir = Join-Path $probeDir $agent.name
        New-Item -ItemType Directory -Force -Path $dir | Out-Null

        $created = Send-Rpc $rpc @{
            method = 'session.create'
            params = @{ command = $command; cols = 100; rows = 30 }
        }
        $id = [string]$created.id
        $settle = if ($agent.name -eq 'codex') { 3000 } else { 0 }
        $bytes = Wait-Quiet $rpc $id $settle
        $listed = Send-Rpc $rpc @{ method = 'session.list' }
        $row = @($listed | Where-Object { $_.id -eq $id })[0]
        if (-not $row -or -not $row.alive -or $row.pid -le 0 -or $bytes -le 0) {
            throw "$($agent.name) no arrancó con proceso vivo y salida"
        }

        # La conexión adjunta sólo envía teclado; la medición va por RPC.
        $attach = New-Rpc
        Send-Rpc $attach @{ method = 'session.attach'; params = @{ id = $id } } | Out-Null
        $resized = Send-Rpc $rpc @{ method = 'session.resize'; params = @{ id = $id; cols = 120; rows = 40 } }
        $listed = Send-Rpc $rpc @{ method = 'session.list' }
        $resizedRow = @($listed | Where-Object { $_.id -eq $id })[0]
        if (-not $resized.ok -or -not $resizedRow.alive -or $resizedRow.cols -ne 120 -or $resizedRow.rows -ne 40) {
            throw "$($agent.name) no se redimensionó vivo a 120x40"
        }

        $keys = if ($agent.name -eq 'codex') { 'HARPEPROBE42' } else { "y`r" }
        $keyBytes = [System.Text.Encoding]::UTF8.GetBytes($keys)
        $attach.writer.WriteLine((ConvertTo-Json -InputObject @{
            event = 'input'
            data = [Convert]::ToBase64String($keyBytes)
        } -Compress -Depth 20))
        Start-Sleep -Milliseconds 2000
        $after = Send-Rpc $rpc @{ method = 'session.stats'; params = @{ id = $id } }
        if ([int]$after.bytes -le $bytes) {
            throw "$($agent.name) no reaccionó al teclado: $bytes -> $($after.bytes)"
        }
        $attach.writer.WriteLine((ConvertTo-Json -InputObject @{ event = 'detach' } -Compress -Depth 20))
        Start-Sleep -Milliseconds 200
        Close-Rpc $attach
        Send-Rpc $rpc @{ method = 'session.close'; params = @{ id = $id } } | Out-Null

        $rows[$agent.name] = @{
            version = (Get-AgentVersion $agent.exe)
            command = ($command -join ' ')
            started = @{
                pid = [int]$row.pid
                alive = [bool]$row.alive
                cols = [int]$row.cols
                rows = [int]$row.rows
                bytes = $bytes
            }
            resize = @{
                ok = [bool]$resized.ok
                alive = [bool]$resizedRow.alive
                cols = [int]$resizedRow.cols
                rows = [int]$resizedRow.rows
            }
            keyboard = @{
                keys = ($keys -replace "`r", '\r')
                bytes_before = $bytes
                bytes_after = [int]$after.bytes
            }
        }
    }
    Close-Rpc $rpc

    $table = [ordered]@{
        schema = 'harpe-windows-agents/v1'
        generated = [DateTime]::UtcNow.ToString('o')
        probe_dir = $probeDir
        agents = $rows
    }
    $fixture = Join-Path $RepoRoot 'crates/harpe-server/fixtures/windows_agents.json'
    New-Item -ItemType Directory -Force -Path (Split-Path $fixture) | Out-Null
    $json = ($table | ConvertTo-Json -Depth 20) + "`n"
    [System.IO.File]::WriteAllText($fixture, $json, (New-Object System.Text.UTF8Encoding($false)))
    Write-Host "tabla escrita en $fixture"
    Write-Host 'PRUEBA4 OK: tres agentes arrancan, responden al teclado y se redimensionan en Windows'
} finally {
    Stop-Daemon
}
