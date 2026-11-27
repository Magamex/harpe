param(
    [switch]$Rebuild
)

# Non-interactive end-to-end check for the instruction library and its block.
# It writes only under target/, never touches the repository's AGENTS.md,
# installs no hooks and reads no global config.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$work = Join-Path $TargetDir "instructions-check-$suffix"
$dir = Join-Path $work 'instructions'
$agents = Join-Path $work 'AGENTS.md'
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

# Windows PowerShell turns native stderr into a terminating error when
# ErrorActionPreference is Stop. Silence it around the calls that report on
# stderr and keep the exit code for the assertions.
function Run-Quiet {
    param([string[]]$Arguments)
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        & $harpe @Arguments 2>$null | Out-Null
        return $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $previous
    }
}

function Run-Text {
    param([string[]]$Arguments)
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        return (& $harpe @Arguments 2>$null | Out-String)
    } finally {
        $ErrorActionPreference = $previous
    }
}

# The generated block has non-ASCII characters. Get-Content and Set-Content
# use the ANSI code page in Windows PowerShell 5.1, so read and write UTF-8
# explicitly to compare the file against what the binary produced.
function Read-AgentFile {
    return [System.IO.File]::ReadAllText($agents, [System.Text.Encoding]::UTF8)
}

function Write-AgentFile {
    param([string]$Text)
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($agents, $Text, $utf8)
}

try {
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    Write-Host "instructions check on $dir"

    $headBefore = & git -C $RepoRoot rev-parse HEAD
    $agentsHashBefore = (Get-FileHash (Join-Path $RepoRoot 'AGENTS.md') -Algorithm SHA256).Hash
    $pluginsBefore = Test-Path (Join-Path $RepoRoot '.opencode/plugins')
    $claudeBefore = Test-Path (Join-Path $RepoRoot '.claude')
    $codexBefore = Test-Path (Join-Path $RepoRoot '.codex')

    Check ((Run-Quiet @('instructions', '--dir', $dir, 'init')) -eq 0 -and (Test-Path (Join-Path $dir '.gitkeep'))) 'instructions init'

    $rust = (& $harpe instructions --dir $dir add `
        --title 'Convenciones de Rust' --why 'Sobrevive entre sesiones' `
        --context rust --body 'Usa cargo fmt antes de cerrar.' | ConvertFrom-Json)
    Check ($LASTEXITCODE -eq 0 -and $rust.title -eq 'Convenciones de Rust') 'instructions add'
    $path = Join-Path $dir ($rust.id + '.md')
    Check (Test-Path $path) 'entry is a plain markdown file'
    $raw = Get-Content $path -Raw
    Check ($raw -match '(?m)^- fecha:' -and $raw -match '(?m)^- motivo:' -and $raw -match '(?m)^- contextos: rust') 'entry has date, motive and contexts'

    & $harpe instructions --dir $dir add `
        --title 'Revision' --why 'Sobrevive entre sesiones' `
        --context review --body 'Lee el diff completo.' | Out-Null
    $withBom = [System.Text.Encoding]::UTF8.GetPreamble() + [System.Text.Encoding]::UTF8.GetBytes(($raw -replace 'cargo fmt', 'cargo fmt --all'))
    [System.IO.File]::WriteAllBytes($path, $withBom)
    $listed = & $harpe instructions --dir $dir list | ConvertFrom-Json
    Check (@($listed).Count -eq 2) 'list works without an index'
    Check (($listed | Where-Object { $_.id -eq $rust.id }).body -match 'cargo fmt --all') 'powershell BOM edit is visible'

    $rendered = Run-Text @('instructions', '--dir', $dir, 'render', '--context', 'rust')
    Check ($rendered -match '<!-- harpe:instructions:start [0-9a-f]{12} -->') 'block has a self-checking start mark'
    Check ($rendered -match '<!-- harpe:instructions:end -->') 'block has an end mark'
    Check ($rendered -match 'contexto: rust') 'render records the context'
    Check ($rendered -match 'cargo fmt --all') 'render loads the entry for its context'
    $other = Run-Text @('instructions', '--dir', $dir, 'render', '--context', 'review')
    Check (-not ($other -match 'cargo fmt --all')) 'a different context does not load the entry'

    Write-AgentFile "# Proyecto`n`nTexto del usuario.`n"
    $before = Read-AgentFile
    $dryArgs = @('instructions', '--dir', $dir, 'install', '--file', $agents, '--context', 'rust', '--allow-outside')
    $dryText = Run-Text $dryArgs
    Check ($dryText -match '<!-- harpe:instructions:start [0-9a-f]{12} -->') 'dry run prints the resulting file'
    Check ((Read-AgentFile) -eq $before) 'dry run does not write the file'

    Check ((Run-Quiet ($dryArgs + @('--apply'))) -eq 0) 'install --apply succeeds'
    $installed = Read-AgentFile
    Check ($installed -match '<!-- harpe:instructions:start [0-9a-f]{12} -->') 'install writes a delimited block'
    Check ($installed.StartsWith($before)) 'text before the block is preserved'
    Check ($installed -match 'Texto del usuario.') 'user text survives the install'
    $backup = $agents + '.harpe-backup'
    Check (Test-Path $backup) 'a backup was written before the overwrite'
    Check (([System.IO.File]::ReadAllText($backup, [System.Text.Encoding]::UTF8)) -eq $before) 'the backup holds the pre-install text'
    Check ((Run-Quiet ($dryArgs + @('--apply'))) -eq 0 -and (Read-AgentFile) -eq $installed) 'a second install is idempotent'
    Check (([System.IO.File]::ReadAllText($backup, [System.Text.Encoding]::UTF8)) -eq $before) 'the first backup is never overwritten'

    $edited = $installed -replace 'cargo fmt --all', 'escrito a mano'
    Write-AgentFile $edited
    Check ((Run-Quiet ($dryArgs + @('--apply'))) -ne 0) 'a hand edit inside the block is not overwritten silently'
    Check ((Read-AgentFile) -eq $edited) 'the hand edit is still on disk'
    Check ((Run-Quiet ($dryArgs + @('--apply', '--force'))) -eq 0) 'force replaces a hand-edited block'
    Check ((Read-AgentFile) -notmatch 'escrito a mano') 'the forced block is the generated one'

    $foreign = "# Proyecto`n`n<!-- gentle-ai:instructions:start -->`n`nTexto ajeno.`n"
    Write-AgentFile $foreign
    Check ((Run-Quiet ($dryArgs + @('--apply', '--force'))) -ne 0) 'a block owned by another tool is never overwritten'
    Check ((Read-AgentFile) -eq $foreign) 'foreign content is unchanged'

    Check ((Run-Quiet @('instructions', '--dir', $dir, 'add', '--title', 'Fuga', '--why', 'Sobrevive', '--context', 'rust', '--body', 'HARPE_API_KEY=abc123')) -ne 0) 'secret-like instructions are rejected before writing'

    Check ((Run-Quiet @('instructions', '--dir', $dir, 'install', '--agent', 'claude', '--context', 'rust')) -ne 0) 'unverified agents need an explicit file'
    $claudeFile = Join-Path $work 'CLAUDE.md'
    Check ((Run-Quiet @('instructions', '--dir', $dir, 'install', '--agent', 'claude', '--file', $claudeFile, '--context', 'rust', '--apply', '--allow-outside')) -eq 0 -and (Test-Path $claudeFile)) 'an explicit file works for any agent'

    $headAfter = & git -C $RepoRoot rev-parse HEAD
    $agentsHashAfter = (Get-FileHash (Join-Path $RepoRoot 'AGENTS.md') -Algorithm SHA256).Hash
    Check ($headBefore -eq $headAfter) 'no commit was created'
    Check ($agentsHashBefore -eq $agentsHashAfter) 'the repository AGENTS.md was not touched'
    Check ((Test-Path (Join-Path $RepoRoot '.opencode/plugins')) -eq $pluginsBefore) 'no plugin was installed'
    Check ((Test-Path (Join-Path $RepoRoot '.claude')) -eq $claudeBefore) 'no .claude directory was created'
    Check ((Test-Path (Join-Path $RepoRoot '.codex')) -eq $codexBefore) 'no .codex directory was created'

    Check ((Run-Quiet @('instructions', '--help')) -eq 0) 'harpe instructions --help'
} finally {
    if (Test-Path $work) { Remove-Item -Path $work -Recurse -Force }
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'INSTRUCTIONS CHECK OK'
exit 0
