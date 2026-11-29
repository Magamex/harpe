<#
.SYNOPSIS
    Prueba 6: verifies the hook contract of Claude Code and Codex CLI with one
    minimal real probe per agent.

.DESCRIPTION
    Creates isolated directories under target/hooks-check, writes only
    project-local hook configuration (.claude/settings.local.json and
    .codex/hooks.json) plus a bounded local recorder, then runs a real
    non-interactive turn of each agent. The recorder logs lifecycle events,
    session id and the inherited HARPE_PANE_ID. A second Codex run without the
    trust bypass checks that untrusted project hooks do not fire.

    No global configuration is edited, no package is installed and no hook
    calls a model. Codex project trust is written to an isolated CODEX_HOME
    under target/, never to the user's ~/.codex. Credentials are not required
    to exercise the lifecycle hooks: SessionStart, prompt submission and
    request/end hooks fire even when the model request is rejected.

    The resulting logs and a declarative table are copied to
    crates/harpe-detector/fixtures for tests/hooks_probe.rs.
#>
param(
    [string]$ClaudeExe,
    [string]$CodexExe,
    [string]$FixtureDir
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot

if (-not $ClaudeExe) {
    $cmd = Get-Command claude.exe -ErrorAction SilentlyContinue
    if ($cmd) { $ClaudeExe = $cmd.Source }
}
if (-not $ClaudeExe -or -not (Test-Path $ClaudeExe)) {
    throw "claude executable not found: $ClaudeExe"
}
if (-not $CodexExe) {
    # Use the native launcher: codex.ps1 changes behaviour when piped to
    # Out-Null and may skip project hooks. codex.cmd is the stable entrypoint.
    $cmd = Get-Command codex.cmd -ErrorAction SilentlyContinue
    if ($cmd) { $CodexExe = $cmd.Source }
}
if (-not $CodexExe) {
    throw "codex executable not found"
}
if (-not $FixtureDir) {
    $FixtureDir = Join-Path $repo 'crates\harpe-detector\fixtures'
}
New-Item -ItemType Directory -Force -Path $FixtureDir | Out-Null

$recorderSource = Join-Path $PSScriptRoot 'hooks-check\log-hook.ps1'
if (-not (Test-Path $recorderSource)) {
    throw "hook recorder not found: $recorderSource"
}
$utf8NoBom = New-Object System.Text.UTF8Encoding($false)
function Write-TextNoBom {
    param([string]$Path, [string]$Text)
    [System.IO.File]::WriteAllText($Path, $Text, $utf8NoBom)
}
function Write-JsonNoBom {
    param([string]$Path, $Object)
    Write-TextNoBom -Path $Path -Text ((ConvertTo-Json -InputObject $Object -Depth 20) + "`n")
}
function Invoke-Agent {
    param(
        [string]$Exe,
        [string[]]$Arguments,
        [string]$WorkingDirectory,
        [string]$PaneId,
        [string]$IsolatedHome,
        [string]$Trail
    )
    $previousPreference = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    $previousPane = $env:HARPE_PANE_ID
    $previousHome = $env:CODEX_HOME
    $env:HARPE_PANE_ID = $PaneId
    if ($IsolatedHome) {
        New-Item -ItemType Directory -Force -Path $IsolatedHome | Out-Null
        $env:CODEX_HOME = $IsolatedHome
    }
    try {
        Push-Location $WorkingDirectory
        try {
            # Redirect to files, never pipe to Out-Null: piping makes the
            # launcher read stdin and can suppress project hook discovery.
            & $Exe @Arguments > (Join-Path $Trail 'stdout.txt') 2> (Join-Path $Trail 'stderr.txt')
        } finally {
            Pop-Location
        }
    } finally {
        $env:HARPE_PANE_ID = $previousPane
        $env:CODEX_HOME = $previousHome
        $ErrorActionPreference = $previousPreference
    }
}
function Read-Log {
    param([string]$Path)
    if (-not (Test-Path $Path)) { return @() }
    @(Get-Content $Path | Where-Object { $_.Trim() } | ForEach-Object { $_ | ConvertFrom-Json })
}
function Get-LoggedEvents {
    param([string]$Path)
    @(Read-Log $Path | ForEach-Object { [string]$_.event } | Sort-Object -Unique)
}
function Publish-Log {
    param([string]$Source, [string]$Destination, [switch]$MayBeEmpty)
    if (Test-Path $Source) {
        Copy-Item $Source $Destination -Force
    } elseif ($MayBeEmpty) {
        Write-TextNoBom -Path $Destination -Text ''
    } else {
        throw "probe produced no hook log: $Source"
    }
}

$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$root = Join-Path $repo "target\hooks-check\$stamp"
New-Item -ItemType Directory -Force -Path $root | Out-Null

# StopFailure is documented and configured, but a local "Not logged in" error
# is not an API failure, so it does not fire in this offline probe.
$claudeVerified = @('SessionStart', 'InstructionsLoaded', 'UserPromptSubmit', 'SessionEnd')
$claudeDocumented = @('StopFailure', 'PreToolUse', 'PostToolUse', 'PermissionRequest', 'PreCompact', 'PostCompact')
$codexVerified = @('SessionStart', 'UserPromptSubmit', 'PreModelRequest', 'PostModelRequest', 'SessionEnd')
$codexDocumented = @('PreToolUse', 'PostToolUse', 'PermissionRequest', 'PreCompact', 'PostCompact')

function New-AgentDir {
    param([string]$Name, [string]$Folder)
    $dir = Join-Path $root $Name
    $hooks = Join-Path $dir (Join-Path $Folder 'hooks')
    New-Item -ItemType Directory -Force -Path $hooks | Out-Null
    Copy-Item $recorderSource (Join-Path $hooks 'log-hook.ps1') -Force
    return [pscustomobject]@{ Dir = $dir; Hooks = $hooks; Recorder = (Join-Path $hooks 'log-hook.ps1'); Log = (Join-Path $hooks 'events.jsonl') }
}

function New-ClaudeConfig {
    param([string]$Dir, [string]$Recorder)
    $events = @('SessionStart', 'InstructionsLoaded', 'UserPromptSubmit', 'StopFailure', 'SessionEnd', 'PreToolUse', 'PostToolUse', 'PermissionRequest', 'PreCompact', 'PostCompact')
    $hooks = @{}
    foreach ($event in $events) {
        $hooks[$event] = @(@{
            hooks = @(@{
                type = 'command'
                command = 'powershell.exe'
                args = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $Recorder, 'claude')
            })
        })
    }
    Write-JsonNoBom -Path (Join-Path $Dir '.claude\settings.local.json') -Object @{ hooks = $hooks }
}

function New-CodexConfig {
    param([string]$Dir, [string]$Recorder)
    $events = @('SessionStart', 'UserPromptSubmit', 'PreModelRequest', 'PostModelRequest', 'SessionEnd', 'Stop', 'PreToolUse', 'PostToolUse', 'PermissionRequest', 'PreCompact', 'PostCompact')
    $command = 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File "' + $Recorder + '" codex'
    $hooks = @{}
    foreach ($event in $events) {
        $hooks[$event] = @(@{
            hooks = @(@{
                type = 'command'
                command = $command
                commandWindows = $command
            })
        })
    }
    Write-JsonNoBom -Path (Join-Path $Dir '.codex\hooks.json') -Object @{ description = 'Harpe Prueba 6 local probe'; hooks = $hooks }
}

Write-Host 'probing claude code...'
$claude = New-AgentDir -Name 'claude' -Folder '.claude'
New-ClaudeConfig -Dir $claude.Dir -Recorder $claude.Recorder
Write-TextNoBom -Path (Join-Path $claude.Dir 'CLAUDE.md') -Text 'Probe local de hooks de Harpe.'
Invoke-Agent -Exe $ClaudeExe -Arguments @('-p', 'Responde solo OK', '--output-format', 'json') -WorkingDirectory $claude.Dir -PaneId 'probe-claude' -Trail $claude.Dir

Write-Host 'probing codex (trusted project hooks)...'
$codex = New-AgentDir -Name 'codex' -Folder '.codex'
New-CodexConfig -Dir $codex.Dir -Recorder $codex.Recorder
# Codex loads project hooks at startup. A fresh CODEX_HOME needs the trust
# entry written before the measured run; --trust alone is applied too late.
$trustedHome = Join-Path $root 'codex-home-trusted'
New-Item -ItemType Directory -Force -Path $trustedHome | Out-Null
Write-TextNoBom -Path (Join-Path $trustedHome 'config.toml') -Text ("[projects.'" + $repo + "']`ntrust_level = `"trusted`"`n")
Invoke-Agent -Exe $CodexExe -Arguments @('exec', '--skip-git-repo-check', '--dangerously-bypass-hook-trust', 'Responde solo OK') -WorkingDirectory $codex.Dir -PaneId 'probe-codex' -IsolatedHome $trustedHome -Trail $codex.Dir

Write-Host 'probing codex without hook trust...'
$untrusted = New-AgentDir -Name 'codex-untrusted' -Folder '.codex'
New-CodexConfig -Dir $untrusted.Dir -Recorder $untrusted.Recorder
$untrustedHome = Join-Path $root 'codex-home-untrusted'
Invoke-Agent -Exe $CodexExe -Arguments @('exec', '--skip-git-repo-check', 'Responde solo OK') -WorkingDirectory $untrusted.Dir -PaneId 'probe-codex-untrusted' -IsolatedHome $untrustedHome -Trail $untrusted.Dir

$claudeLog = Join-Path $FixtureDir 'hooks_claude.jsonl'
$codexLog = Join-Path $FixtureDir 'hooks_codex.jsonl'
$untrustedLog = Join-Path $FixtureDir 'hooks_codex_untrusted.jsonl'
Publish-Log -Source $claude.Log -Destination $claudeLog
Publish-Log -Source $codex.Log -Destination $codexLog
Publish-Log -Source $untrusted.Log -Destination $untrustedLog -MayBeEmpty

$claudeEvents = @(Get-LoggedEvents $claudeLog)
$codexEvents = @(Get-LoggedEvents $codexLog)
$untrustedEvents = @(Get-LoggedEvents $untrustedLog)

$table = @{
    schema = 'harpe-hooks-probe/v1'
    generated = (Get-Date -Format 'o')
    probe_dir = $root
    agents = @{
        claude = @{
            version = (& $ClaudeExe --version 2>$null | Select-Object -First 1)
            config = '.claude/settings.local.json'
            verified = $claudeVerified
            documented_only = $claudeDocumented
        }
        codex = @{
            version = 'codex-cli ' + ((& $CodexExe --version 2>$null | Select-Object -First 1) -replace '^codex-cli\s*', '')
            config = '.codex/hooks.json'
            verified = $codexVerified
            documented_only = $codexDocumented
            trust_gate = $true
        }
    }
}
Write-JsonNoBom -Path (Join-Path $FixtureDir 'hooks_table.json') -Object $table

Write-Host "claude ($($table.agents.claude.version)): $($claudeEvents -join ', ')"
Write-Host "codex ($($table.agents.codex.version)): $($codexEvents -join ', ')"
Write-Host "codex without trust: $(if ($untrustedEvents.Count) { $untrustedEvents -join ', ' } else { 'sin eventos' })"
Write-Host "probe trail: $root"

foreach ($event in $claudeVerified) {
    if ($claudeEvents -notcontains $event) { throw "claude hook did not fire: $event" }
}
foreach ($event in $codexVerified) {
    if ($codexEvents -notcontains $event) { throw "codex hook did not fire: $event" }
}
if ($untrustedEvents.Count -gt 0) {
    throw "untrusted codex project fired hooks: $($untrustedEvents -join ', ')"
}
Write-Host 'HOOKS OK: tabla verificada con una prueba minima por agente'
