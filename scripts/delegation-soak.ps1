# Soak the delegation flow on a private daemon and pipe. It never touches the
# user's daemon, repo or `.harpe`: the fixture lives under target/.
#
# For each cycle it applies a worktree, launches a delegated panel with a short
# handoff, waits, retires the panel and records a human verdict. While it runs
# it samples daemon memory/CPU, sessions, stats, `delegate list`/`value` and
# `git worktree list`, then checks that they agree and writes the evidence to
# target/delegation-soak-<suffix>/.
param(
    [int]$Minutes = 20,
    [int]$Agents = 4,
    [int]$Cycles = 3,
    [switch]$Keep,
    [switch]$SelfTest,
    [switch]$Rebuild
)

# One-hour style scripts in this repo share helpers that only write under
# target/ and keep the private pipe local.
. (Join-Path $PSScriptRoot 'lib.ps1')

function Stop-WithError {
    param([string]$Message)
    [Console]::Error.WriteLine($Message)
    exit 2
}

if ($Minutes -lt 15) {
    Stop-WithError "-Minutes debe ser >= 15 (recibido $Minutes); el soak es de 15-20 min"
}
if ($Agents -lt 4) {
    Stop-WithError "-Agents debe ser >= 4 (recibido $Agents)"
}
if ($Cycles -lt 3) {
    Stop-WithError "-Cycles debe ser >= 3 (recibido $Cycles)"
}

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
if (-not (Test-Path $harpe)) {
    Stop-WithError "no se encontró el binario: $harpe"
}

# One source of truth for samples.csv: the header and every row are built from
# this list, so a field can never shift the columns.
$script:sampleColumns = @(
    'time', 'phase', 'elapsed_s', 'daemon_ws_mb', 'daemon_cpu_s', 'mux_ws_mb',
    'alive', 'delegated', 'total_bytes', 'worktrees', 'list_delegations',
    'list_activas', 'value_measured', 'value_pending'
)

function Get-SampleHeader {
    return ($script:sampleColumns -join ',')
}

function New-SampleLine {
    param(
        [string]$Phase,
        [int]$Elapsed,
        $Ws,
        $Cpu,
        $MuxWs,
        [int]$Alive,
        [int]$Delegated,
        $Total,
        [int]$Worktrees,
        $ListDelegaciones,
        $ListActivas,
        $ValueMeasured,
        $ValuePending
    )
    $values = @(
        (Get-Date -Format 'o'), $Phase, $Elapsed, $Ws, $Cpu, $MuxWs, $Alive,
        $Delegated, $Total, $Worktrees, $ListDelegaciones, $ListActivas,
        $ValueMeasured, $ValuePending
    )
    # One scalar string per column: an accidental array cannot add a field.
    return ($values | ForEach-Object { [string](@($_) | Select-Object -First 1) }) -join ','
}

if ($SelfTest) {
    $git = Get-Command git -ErrorAction SilentlyContinue
    if (-not $git) { Stop-WithError 'git no está disponible' }
    $plan = [ordered]@{
        schema = 'harpe-delegation-soak/v1'
        selftest = 'OK'
        harpe = $harpe
        minutes = $Minutes
        agents = $Agents
        cycles = $Cycles
        note = 'no se creó ningún repo, pipe ni daemon'
    }
    $header = Get-SampleHeader
    $sample = New-SampleLine -Phase 'selftest' -Elapsed 0 -Ws 1 -Cpu 0 -MuxWs '' `
        -Alive 1 -Delegated 0 -Total 0 -Worktrees 1 -ListDelegaciones 0 `
        -ListActivas 0 -ValueMeasured 0 -ValuePending 0
    $headerCount = ($header -split ',').Count
    $rowCount = ($sample -split ',').Count
    if ($headerCount -ne $rowCount) {
        [Console]::Error.WriteLine("samples.csv: cabecera $headerCount columnas, fila $rowCount")
        exit 3
    }
    $plan.samples = [ordered]@{
        header_columns = $headerCount
        row_columns = $rowCount
    }
    ($plan | ConvertTo-Json -Depth 5)
    exit 0
}

$ErrorActionPreference = 'Stop'
$suffix = [guid]::NewGuid().ToString('N').Substring(0, 8)
$runDir = Join-Path $TargetDir "delegation-soak-$suffix"
$repo = Join-Path $runDir 'repo'
$dir = Join-Path $repo '.harpe'
$pipe = "\\.\pipe\harpe-delegation-soak-$suffix"
$daemonLog = Join-Path $runDir 'daemon.log'
$samplesCsv = Join-Path $runDir 'samples.csv'
$started = Get-Date
$deadline = $started.AddMinutes($Minutes)
$daemon = $null
$baseIds = @()
$parent = $null
$agentCommands = @()
$cycleReports = @()
$failures = [System.Collections.Generic.List[string]]::new()
$lastBytes = @{}
$wsBase = $null
$wsLast = $null
$wsDriftReported = $false
$sampleCount = 0
$delegatedId = $null
$cycleWindow = [math]::Max(1, [math]::Floor($Minutes / $Cycles))

function Add-Failure {
    param([string]$Message)
    if (-not $script:failures.Contains($Message)) {
        $script:failures.Add($Message)
        Write-Host "FAIL: $Message"
    }
}

function Invoke-Harpe {
    param([string[]]$Arguments)
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $lines = & $script:harpe @Arguments 2>&1
        $code = $LASTEXITCODE
        return [pscustomobject]@{ code = $code; text = (($lines | Out-String).Trim()) }
    } finally {
        $ErrorActionPreference = $previous
    }
}

function Invoke-Json {
    param([string[]]$Arguments)
    $result = Invoke-Harpe $Arguments
    if ($result.code -ne 0) {
        throw ("harpe " + ($Arguments -join ' ') + " falló: " + $result.text)
    }
    return ($result.text | ConvertFrom-Json)
}

function Invoke-Git {
    param([string[]]$Arguments)
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $lines = & git @Arguments 2>&1
        $code = $LASTEXITCODE
        $text = (($lines | Out-String).Trim())
    } finally {
        $ErrorActionPreference = $previous
    }
    if ($code -ne 0) {
        throw ("git " + ($Arguments -join ' ') + " falló: " + $text)
    }
    return $text
}

function Get-WorktreeEntries {
    $text = Invoke-Git @('-C', $script:repo, 'worktree', 'list', '--porcelain')
    return @($text -split "`r?`n" | Where-Object { $_ -like 'worktree *' })
}

function Get-MuxWorkingSetMb {
    $process = Get-Process -Name harpe -ErrorAction SilentlyContinue |
        Where-Object { $_.Id -ne $script:daemon.Id } |
        Sort-Object WorkingSet64 -Descending |
        Select-Object -First 1
    if ($process) { return [math]::Round($process.WorkingSet64 / 1MB, 1) }
    return ''
}

function Write-Sample {
    param([string]$Phase)

    if ($script:daemon.HasExited) {
        Add-Failure 'el daemon terminó durante el soak'
        throw 'el daemon terminó durante el soak'
    }
    $script:daemon.Refresh()
    $elapsed = [int]((Get-Date) - $script:started).TotalSeconds

    $listed = Invoke-Json @('server', 'list', '--pipe', $script:pipe)
    $alive = 0
    $delegated = 0
    foreach ($info in @($listed)) {
        $id = [string]$info.id
        if ($script:baseIds -contains $id -or $id -eq [string]$script:delegatedId) {
            if ($info.alive) { $alive++ } else { Add-Failure "sesión muerta: $id" }
            if ($info.delegated) { $delegated++ }
        } else {
            Add-Failure "sesión inesperada: $id"
        }
    }

    $known = @($script:baseIds)
    if ($script:delegatedId) { $known += $script:delegatedId }
    $total = [int64]0
    foreach ($id in $known) {
        $stats = Invoke-Json @('server', 'stats', '--pipe', $script:pipe, $id)
        $bytes = [int64]$stats.total_bytes
        if ($script:lastBytes.ContainsKey($id) -and $bytes -lt $script:lastBytes[$id]) {
            Add-Failure "el contador de bytes retrocede en $id"
        }
        $script:lastBytes[$id] = $bytes
        $total += $bytes
    }

    $worktrees = (Get-WorktreeEntries).Count
    $list = Invoke-Json @('delegate', '--dir', $script:dir, 'list')
    $value = Invoke-Json @('delegate', '--dir', $script:dir, 'value')
    $ws = [math]::Round($script:daemon.WorkingSet64 / 1MB, 1)
    $cpu = [math]::Round($script:daemon.CPU, 1)
    $muxWs = @(Get-MuxWorkingSetMb) | Select-Object -First 1

    $script:wsLast = $ws
    if ($elapsed -ge 60 -and $null -eq $script:wsBase) { $script:wsBase = $ws }
    if ($null -ne $script:wsBase -and -not $script:wsDriftReported -and $ws -gt $script:wsBase + 16) {
        Add-Failure ("WS del daemon subió de {0} MB a {1} MB" -f $script:wsBase, $ws)
        $script:wsDriftReported = $true
    }
    if ($ws -gt 128) {
        Add-Failure "WS del daemon $ws MB > 128"
    }

    $script:sampleCount++
    $line = New-SampleLine -Phase $Phase -Elapsed $elapsed -Ws $ws -Cpu $cpu `
        -MuxWs $muxWs -Alive $alive -Delegated $delegated -Total $total `
        -Worktrees $worktrees -ListDelegaciones $list.delegaciones `
        -ListActivas $list.activas -ValueMeasured $value.measured `
        -ValuePending $value.pending
    Add-Content -Path $script:samplesCsv -Value $line
    Write-Host ("sample {0} ws={1}MB cpu={2}s alive={3} delegated={4} bytes={5} worktrees={6} list={7}/{8} value={9}/{10}" -f `
        $Phase, $ws, $cpu, $alive, $delegated, $total, $worktrees,
        $list.delegaciones, $list.activas, $value.measured, $value.pending)
}

function Wait-AndSample {
    param([datetime]$When, [string]$Phase)
    while ((Get-Date) -lt $When) {
        $remaining = [int][math]::Ceiling(($When - (Get-Date)).TotalSeconds)
        Start-Sleep -Seconds ([math]::Max(1, [math]::Min(15, $remaining)))
        Write-Sample $Phase
    }
}

function Assert-CycleCoherence {
    param([int]$Cycle)

    $list = Invoke-Json @('delegate', '--dir', $script:dir, 'list')
    if ([int]$list.delegaciones -ne $Cycle) {
        Add-Failure "list.delegaciones=$($list.delegaciones) en el ciclo $Cycle"
    }
    if ([int]$list.activas -ne 0) {
        Add-Failure "list.activas=$($list.activas) tras retirar el ciclo $Cycle"
    }
    if ([int]$list.sin_ruta -ne 0) {
        Add-Failure "list.sin_ruta=$($list.sin_ruta) en el ciclo $Cycle"
    }
    if ([int]$list.ocultas -ne 0) {
        Add-Failure "list.ocultas=$($list.ocultas) en el ciclo $Cycle"
    }
    if ([int]$list.con_resultado -ne $Cycle) {
        Add-Failure "list.con_resultado=$($list.con_resultado) en el ciclo $Cycle"
    }

    $value = Invoke-Json @('delegate', '--dir', $script:dir, 'value')
    if ([int]$value.measured -ne $Cycle) {
        Add-Failure "value.measured=$($value.measured) en el ciclo $Cycle"
    }
    if ([int]$value.pending -ne 0) {
        Add-Failure "value.pending=$($value.pending) en el ciclo $Cycle"
    }
    foreach ($row in @($value.by_reason)) {
        if ($row.reason -eq 'sin motivo') {
            Add-Failure "value tiene una fila 'sin motivo' en el ciclo $Cycle"
        }
    }

    $worktrees = (Get-WorktreeEntries).Count
    if ($worktrees -ne 1) {
        Add-Failure "quedan $worktrees worktrees en el ciclo $Cycle"
    }

    $audit = Join-Path $script:dir 'delegations.jsonl'
    if (Test-Path $audit) {
        $lines = @(Get-Content $audit)
        $applies = @($lines | Where-Object { $_ -match '"action":"apply"' }).Count
        $removes = @($lines | Where-Object { $_ -match '"action":"remove"' }).Count
        $outcomes = @($lines | Where-Object { $_ -match '"action":"outcome"' }).Count
        if ($applies -ne $Cycle) { Add-Failure "audit apply=$applies en el ciclo $Cycle" }
        if ($removes -ne $Cycle) { Add-Failure "audit remove=$removes en el ciclo $Cycle" }
        if ($outcomes -ne $Cycle) { Add-Failure "audit outcome=$outcomes en el ciclo $Cycle" }
    } else {
        Add-Failure "el audit no existe en el ciclo $Cycle"
    }
}

try {
    New-Item -ItemType Directory -Force -Path $runDir | Out-Null
    New-Item -ItemType Directory -Force -Path $repo | Out-Null
    Set-Content -Path $samplesCsv -Value (Get-SampleHeader)

    Invoke-Git @('-C', $repo, 'init', '-q') | Out-Null
    Invoke-Git @('-C', $repo, 'config', 'user.email', 'soak@example.test') | Out-Null
    Invoke-Git @('-C', $repo, 'config', 'user.name', 'Harpe Soak') | Out-Null
    New-Item -ItemType Directory -Force -Path (Join-Path $repo 'src') | Out-Null
    Set-Content -Path (Join-Path $repo '.gitignore') -Value '.harpe/'
    Set-Content -Path (Join-Path $repo 'README.md') -Value 'semilla'
    Set-Content -Path (Join-Path $repo 'src/nota.txt') -Value 'original'
    Invoke-Git @('-C', $repo, 'add', '.gitignore', 'README.md', 'src/nota.txt') | Out-Null
    Invoke-Git @('-C', $repo, 'commit', '-q', '-m', 'seed') | Out-Null
    # The first cycle freezes this uncommitted change; it is restored at the end.
    Set-Content -Path (Join-Path $repo 'README.md') -Value 'cambio sin commit'

    $daemon = Start-Process -FilePath $harpe `
        -ArgumentList @('server', 'serve', '--pipe', $pipe) `
        -PassThru -WindowStyle Hidden -RedirectStandardError $daemonLog
    if (-not (Wait-Daemon $harpe $pipe 100)) {
        throw 'el daemon privado no arrancó'
    }

    $agentsFound = @()
    foreach ($name in @('opencode', 'claude', 'codex')) {
        $found = Get-Command $name -All -ErrorAction SilentlyContinue |
            Where-Object { $_.CommandType -eq 'Application' -and $_.Source -notlike '*.ps1' } |
            Select-Object -First 1
        if ($found) { $agentsFound += $found.Source }
    }
    $baseTick = 'for /L %i in (1,1,7200) do @(ping -n 2 127.0.0.1 >nul & echo TICK_%i)'
    for ($i = 1; $i -le $Agents; $i++) {
        if ($agentsFound.Count -gt 0) {
            $exe = $agentsFound[($i - 1) % $agentsFound.Count]
            $created = Invoke-Json @('server', 'new', '--pipe', $pipe, '--', $exe)
            $agentCommands += (Split-Path $exe -Leaf)
        } else {
            $created = Invoke-Json @('server', 'new', '--pipe', $pipe, '--', 'cmd.exe', '/k', $baseTick)
            $agentCommands += 'cmd.exe'
        }
        $baseIds += [string]$created.id
    }
    $parent = $baseIds[0]
    Write-Host "pipe: $pipe"
    Write-Host "repo: $repo"
    Write-Host "ids base: $($baseIds -join ', ')"
    Write-Host "panel padre: $parent"
    Write-Host "abre otro terminal con: $harpe mux --pipe $pipe $parent"
    Write-Host 'la TUI es manual: el script no maneja D, b, V ni L'

    Write-Sample 'start'

    for ($cycle = 1; $cycle -le $Cycles; $cycle++) {
        $cycleDeadline = $started.AddMinutes($cycle * $cycleWindow)
        $worktree = Join-Path $runDir "repo-harpe-soak-$cycle"
        $promptText = "HANDOFF-SOAK-$suffix-$cycle"
        $promptFile = Join-Path $runDir "handoff-$cycle.md"
        # No trailing newline: the daemon compares the exact prompt text with
        # the command argument, and `Set-Content` would add one.
        [System.IO.File]::WriteAllText(
            $promptFile,
            $promptText,
            (New-Object System.Text.UTF8Encoding($false))
        )

        $applied = Invoke-Json @(
            'delegate', '--repo', $repo, '--dir', $dir, 'apply',
            '--reason', 'explorar', '--path', 'README.md',
            '--worktree', $worktree, '--approve'
        )
        if ([string]$applied.worktree -ne $worktree) {
            Add-Failure "apply devolvió un worktree distinto: $($applied.worktree)"
        }
        $candidate = [string]$applied.candidate

        $panelTick = "echo $promptText & for /L %i in (1,1,120) do @(ping -n 2 127.0.0.1 >nul)"
        $delegated = Invoke-Json @(
            'server', 'delegate', '--pipe', $pipe, '--parent', $parent,
            '--repo', $repo, '--worktree', $worktree, '--reason', 'explorar',
            '--candidate', $candidate, '--prompt', $promptFile,
            '--cols', '80', '--rows', '24', '--approve',
            '--', 'cmd.exe', '/k', $panelTick
        )
        $delegatedId = [string]$delegated.id
        $token = [string]$delegated.token
        Write-Host "ciclo ${cycle}: delegado $delegatedId en $worktree"

        $panelUntil = (Get-Date).AddMinutes([math]::Min(2, [math]::Max(1, $cycleWindow - 1)))
        Wait-AndSample $panelUntil "delegated-$cycle"

        $retired = Invoke-Json @('server', 'retire', $delegatedId, '--token', $token, '--approve', '--pipe', $pipe)
        if (-not $retired.ok) { Add-Failure "retire falló en el ciclo ${cycle}: $($retired | ConvertTo-Json -Compress)" }
        $delegatedId = $null
        if (Test-Path $worktree) { Add-Failure "el worktree sigue en disco en el ciclo $cycle" }

        $outcome = Invoke-Json @(
            'delegate', '--dir', $dir, 'outcome', '--worktree', $worktree,
            '--verdict', 'valio', '--note', 'soak'
        )
        if ([string]$outcome.verdict -ne 'valio') {
            Add-Failure "outcome no registró valio en el ciclo $cycle"
        }

        Assert-CycleCoherence -Cycle $cycle
        $cycleReports += [ordered]@{
            cycle = $cycle
            worktree = $worktree
            candidate = $candidate
            delegated_id = [string]$delegated.id
        }

        Wait-AndSample $cycleDeadline "cycle-$cycle"
    }

    Wait-AndSample $deadline 'final'
    Write-Sample 'final'

    $worktrees = (Get-WorktreeEntries).Count
    if ($worktrees -ne 1) { Add-Failure "worktrees finales: $worktrees (se esperaba 1)" }
    $list = Invoke-Json @('delegate', '--dir', $dir, 'list')
    $value = Invoke-Json @('delegate', '--dir', $dir, 'value')
    if ([int]$list.activas -ne 0) { Add-Failure "list.activas final=$($list.activas)" }
    if ([int]$value.pending -ne 0) { Add-Failure "value.pending final=$($value.pending)" }
    if ([int]$value.measured -ne $Cycles) { Add-Failure "value.measured final=$($value.measured)" }

    $log = ''
    if (Test-Path $daemonLog) { $log = Get-Content $daemonLog -Raw }
    if ($log -match '(?i)panic') { Add-Failure 'el log del daemon contiene panic' }
    if ($log -match '(?i)error') { Add-Failure 'el log del daemon contiene error' }

    Invoke-Git @('-C', $repo, 'checkout', '--', '.') | Out-Null
    $status = Invoke-Git @('-C', $repo, 'status', '--porcelain')
    if ($status.Trim().Length -gt 0) { Add-Failure "git status final no está limpio: $status" }
} catch {
    Add-Failure $_.Exception.Message
} finally {
    $finalSessions = $null
    $finalList = ''
    $finalValue = $null
    $worktreesText = ''
    $traceText = ''
    if ($daemon) {
        try { $finalSessions = Invoke-Json @('server', 'list', '--pipe', $pipe) } catch { }
        try { $finalList = (Invoke-Harpe @('delegate', '--dir', $dir, 'list', '--text')).text } catch { }
        try { $finalValue = Invoke-Json @('delegate', '--dir', $dir, 'value') } catch { }
        try { $worktreesText = (Invoke-Git @('-C', $repo, 'worktree', 'list')) } catch { }
        try { $traceText = (Invoke-Harpe @('delegate', '--dir', $dir, 'trace', '--text')).text } catch { }

        foreach ($id in $baseIds) {
            Invoke-Harpe @('server', 'close', '--pipe', $pipe, $id) | Out-Null
        }
        Invoke-Harpe @('server', 'shutdown', '--pipe', $pipe) | Out-Null
        if (-not $daemon.WaitForExit(5000)) { $daemon.Kill() }
    }

    if (Test-Path $runDir) {
        try {
            if ($null -ne $finalSessions) {
                ($finalSessions | ConvertTo-Json -Depth 10) | Set-Content -Path (Join-Path $runDir 'final-sessions.json')
            }
            Set-Content -Path (Join-Path $runDir 'final-list.txt') -Value $finalList
            if ($null -ne $finalValue) {
                ($finalValue | ConvertTo-Json -Depth 10) | Set-Content -Path (Join-Path $runDir 'final-value.json')
            }
            Set-Content -Path (Join-Path $runDir 'worktrees.txt') -Value $worktreesText
            Set-Content -Path (Join-Path $runDir 'trace.txt') -Value $traceText

            $summary = [ordered]@{
                schema = 'harpe-delegation-soak/v1'
                result = $(if ($failures.Count -eq 0) { 'OK' } else { 'FAIL' })
                failures = @($failures)
                started = $started.ToString('o')
                finished = (Get-Date).ToString('o')
                minutes = $Minutes
                agents = $Agents
                cycles = $Cycles
                samples = $sampleCount
                pipe = $pipe
                repo = $repo
                dir = $dir
                base_ids = @($baseIds)
                parent = $parent
                agents_used = @($agentCommands)
                cycle_reports = @($cycleReports)
                daemon_ws_first_mb = $wsBase
                daemon_ws_last_mb = $wsLast
            }
            ($summary | ConvertTo-Json -Depth 10) | Set-Content -Path (Join-Path $runDir 'summary.json')
        } catch {
            Write-Host "no se pudo escribir el resumen: $($_.Exception.Message)"
        }
    }

    $result = if ($failures.Count -eq 0) { 'OK' } else { 'FAIL' }
    Write-Host "resultado: $result"
    foreach ($failure in $failures) { Write-Host "  - $failure" }
    if (Test-Path $runDir) {
        if ($Keep) {
            Write-Host "evidencia conservada en $runDir"
        } else {
            Write-Host "evidencia: $runDir (usa -Keep para conservarla)"
            Remove-Item -Recurse -Force $runDir
        }
    }
    if ($failures.Count -gt 0) { exit 1 }
    exit 0
}
