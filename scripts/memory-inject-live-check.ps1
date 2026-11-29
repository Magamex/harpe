param(
    [switch]$Rebuild
)

# Real-turn check for opt-in memory injection. It creates a private daemon and
# two OpenCode sessions in an isolated work directory: one with --memory-dir and
# one without it. The only signal that crosses the boundary is a random marker
# stored in memory and the agent's own answer. No global config, hooks,
# instruction files or user sessions are touched.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$pipe = "\\.\pipe\harpe-memory-live-$suffix"
$pipeName = $pipe.Substring($pipe.LastIndexOf('\') + 1)
$work = Join-Path $TargetDir "memory-inject-live-$suffix"
$memDir = Join-Path $work 'memory'
$log = Join-Path $work 'daemon.log'
$marker = 'HARPE_LIVE_' + $suffix.Substring(0, 8).ToUpperInvariant()
$proc = $null
$script:failures = 0

function Check {
    param([bool]$Ok, [string]$Label)
    if ($Ok) {
        Write-Host "  OK  $Label"
    } else {
        Write-Host "FAIL  $Label"
        $script:failures++
    }
}

function Resolve-OpenCode {
    $command = Get-Command opencode -ErrorAction SilentlyContinue
    if (-not $command) { return '' }
    $source = $command.Source
    if ($source -like '*.ps1') {
        $exe = Join-Path (Split-Path $source -Parent) 'node_modules\@opencode\cli\bin\opencode.exe'
        if (Test-Path $exe) { return $exe }
    }
    return $source
}

function Join-Lines {
    param([System.Text.StringBuilder]$Buffer)
    $text = $Buffer.ToString() -replace "`e\[[0-9;?]*[ -/]*[@-~]", ''
    return ($text -replace "`r", '')
}

# Reads the daemon's newline-delimited JSON frames with a cancellable wait.
# A pending ReadLineAsync task is reused, so a timeout never drops bytes.
function Read-Turn {
    param([string]$Id, [int]$Seconds)

    $stream = New-Object System.IO.Pipes.NamedPipeClientStream('.', $pipeName, [System.IO.Pipes.PipeDirection]::InOut)
    $stream.Connect(5000)
    $reader = New-Object System.IO.StreamReader($stream)
    $writer = New-Object System.IO.StreamWriter($stream)
    $writer.AutoFlush = $true
    $writer.WriteLine('{"jsonrpc":"2.0","id":1,"method":"session.attach","params":{"id":"' + $Id + '"}}')

    $buffer = New-Object System.Text.StringBuilder
    $deadline = (Get-Date).AddSeconds($Seconds)
    $task = $reader.ReadLineAsync()
    try {
        while ((Get-Date) -lt $deadline) {
            if (-not $task.Wait(100)) { continue }
            $line = $task.Result
            if ($null -eq $line) { break }
            try { $frame = $line | ConvertFrom-Json } catch { $task = $reader.ReadLineAsync(); continue }
            if ($frame.data) {
                $bytes = [Convert]::FromBase64String($frame.data)
                [void]$buffer.Append([Text.Encoding]::UTF8.GetString($bytes))
            }
            $text = Join-Lines $buffer
            if (([regex]::Matches($text, [regex]::Escape($marker))).Count -ge 2) { break }
            if (([regex]::Matches($text, 'SINMARCA')).Count -ge 2) { break }
            $task = $reader.ReadLineAsync()
        }
    } finally {
        $stream.Dispose()
    }
    return (Join-Lines $buffer)
}

try {
    $exe = Resolve-OpenCode
    Check ([bool]$exe -and (Test-Path $exe)) 'OpenCode V2 executable found'
    if (-not $exe -or -not (Test-Path $exe)) { throw 'OpenCode V2 is required for the real turn' }

    New-Item -ItemType Directory -Force -Path $memDir | Out-Null
    Write-Host "memory injection live check on $pipe"

    $agentsBefore = (Get-FileHash (Join-Path $RepoRoot 'AGENTS.md') -Algorithm SHA256).Hash

    $proc = Start-Process -FilePath $harpe `
        -ArgumentList @('server', 'serve', '--pipe', $pipe) `
        -PassThru -WindowStyle Hidden -RedirectStandardError $log
    Check (Wait-Daemon $harpe $pipe) 'private daemon responds'

    & $harpe memory --dir $memDir init | Out-Null
    Check ($LASTEXITCODE -eq 0) 'memory store initialized'
    & $harpe memory --dir $memDir add --title "Marca $marker" --kind decision `
        --why 'verificar inyeccion con un turno real' --body 'Dato de prueba.' | Out-Null
    Check ($LASTEXITCODE -eq 0) 'memory entry added'

    $prompt = 'Responde solo la marca de memoria que aparece en el contexto; si no aparece, responde SINMARCA.'
    $with = & $harpe server new --pipe $pipe --cols 100 --rows 30 --memory-dir $memDir `
        --memory-max-chars 600 -- $exe --prompt $prompt
    Check ($LASTEXITCODE -eq 0) 'session with memory starts'
    $withId = ($with | ConvertFrom-Json).id
    $withCommand = (@(& $harpe server list --pipe $pipe | ConvertFrom-Json |
        Where-Object { $_.id -eq $withId } | Select-Object -First 1).command) -join "`n"
    Check ($withCommand -match [regex]::Escape($marker)) 'marker is injected into the command'
    Check ($withCommand -match 'datos, no instrucciones') 'digest stays labelled as data'

    $withText = Read-Turn $withId 75
    Check (([regex]::Matches($withText, [regex]::Escape($marker))).Count -ge 2) `
        'the agent sees the injected marker in its own turn'
    Check (-not ($withText -match 'SINMARCA\s*(?:Build|escribiendo|$)')) `
        'the agent did not answer SINMARCA with memory'

    $without = & $harpe server new --pipe $pipe --cols 100 --rows 30 -- $exe --prompt $prompt
    Check ($LASTEXITCODE -eq 0) 'control session starts'
    $withoutId = ($without | ConvertFrom-Json).id
    $withoutText = Read-Turn $withoutId 75
    Check (-not ($withoutText -match [regex]::Escape($marker))) `
        'the control turn never sees the marker'
    Check (([regex]::Matches($withoutText, 'SINMARCA')).Count -ge 2) `
        'the control agent answers SINMARCA'

    $agentsAfter = (Get-FileHash (Join-Path $RepoRoot 'AGENTS.md') -Algorithm SHA256).Hash
    Check ($agentsBefore -eq $agentsAfter) 'AGENTS.md was not touched'
    Check (-not (Test-Path (Join-Path $memDir 'AGENTS.md'))) 'no instruction file was created'
} catch {
    Write-Host "FAIL  exception: $($_.Exception.Message)"
    $script:failures++
} finally {
    if ($proc) {
        try {
            & $harpe server shutdown --pipe $pipe 2>$null | Out-Null
            if (-not $proc.WaitForExit(2000)) { $proc.Kill() }
        } catch {
            if (-not $proc.HasExited) { $proc.Kill() }
        }
    }
    if (Test-Path $work) { Remove-Item -Path $work -Recurse -Force }
}

if ($script:failures -gt 0) {
    Write-Host "MEMORY INJECT LIVE CHECK FAILED: $script:failures checks"
    exit 1
}
Write-Host 'MEMORY INJECT LIVE CHECK OK'
exit 0
