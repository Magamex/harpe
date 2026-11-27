param(
    [switch]$Rebuild
)

# End-to-end check for the verified skill convention: plain Markdown sources,
# a compact registry, a generated SKILL.md, guardrails and backups. Everything
# runs inside target/ with a private current directory; the real repository is
# never touched and no hooks or global config are installed.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$work = Join-Path $TargetDir "skills-check-$suffix"
$repo = Join-Path $work 'repo'
$store = Join-Path $repo '.harpe/skills'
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
# ErrorActionPreference is Stop; keep the exit code and silence stderr.
function Run {
    param([string[]]$Arguments)
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $text = (& $harpe @Arguments 2>$null | Out-String)
        return [pscustomobject]@{ Code = $LASTEXITCODE; Text = $text }
    } finally {
        $ErrorActionPreference = $previous
    }
}

function Utf8 {
    return New-Object System.Text.UTF8Encoding($false)
}

try {
    New-Item -ItemType Directory -Force -Path $repo | Out-Null
    New-Item -ItemType Directory -Force -Path (Join-Path $repo '.ssh') | Out-Null
    [System.IO.File]::WriteAllText((Join-Path $repo '.ssh/config'), 'Host ejemplo')
    $outside = Join-Path $work 'fuera-skills'
    New-Item -ItemType Directory -Force -Path $outside | Out-Null

    Write-Host "skills check on $repo"

    $headBefore = & git -C $RepoRoot rev-parse HEAD
    $agentsHashBefore = (Get-FileHash (Join-Path $RepoRoot 'AGENTS.md') -Algorithm SHA256).Hash
    $realSkills = Join-Path $RepoRoot '.opencode/skills'
    $skillsBefore = Test-Path $realSkills
    $pluginsBefore = Test-Path (Join-Path $RepoRoot '.opencode/plugins')

    Check ((Run @('skills', '--dir', $store, 'init')).Code -eq 0 -and (Test-Path (Join-Path $store '.gitkeep'))) 'skills init'

    $rust = Run @('skills', '--dir', $store, 'add', '--title', 'Revision: diff', `
        '--description', 'Reviews a frozen change before approval', `
        '--why', 'Sobrevive entre sesiones', '--context', 'rust', `
        '--body', 'Lee el diff completo antes de opinar.')
    $entry = $rust.Text | ConvertFrom-Json
    Check ($rust.Code -eq 0 -and $entry.title -eq 'Revision: diff') 'skills add'
    $path = Join-Path $store ($entry.id + '.md')
    Check (Test-Path $path) 'entry is a plain markdown file'
    $raw = [System.IO.File]::ReadAllText($path, (Utf8))
    Check ($raw -match '(?m)^- description:' -and $raw -match '(?m)^- motivo:' -and $raw -match '(?m)^- contextos: rust') 'entry has description, motive and contexts'

    $review = (Run @('skills', '--dir', $store, 'add', '--title', 'Revision', `
        '--description', 'Lee el diff completo', '--why', 'Sobrevive', `
        '--context', 'review', '--body', 'Pide revision independiente.')).Text | ConvertFrom-Json
    $withBom = (Utf8).GetPreamble() + [System.Text.Encoding]::UTF8.GetBytes(($raw -replace 'opinar', 'pensar'))
    [System.IO.File]::WriteAllBytes($path, $withBom)
    $listed = (Run @('skills', '--dir', $store, 'list')).Text | ConvertFrom-Json
    Check (@($listed).Count -eq 2) 'list works without an index'
    Check (($listed | Where-Object { $_.id -eq $entry.id }).body -match 'pensar') 'powershell BOM edit is visible'
    Check ((Run @('skills', '--dir', $store, 'show', $entry.id)).Text -match '(?m)^- description:') 'show prints the stored markdown'

    $rendered = Run @('skills', '--dir', $store, 'render', $entry.id)
    $plain = $rendered.Text -replace "`r", ''
    Check ($rendered.Code -eq 0 -and $plain -match '(?m)^name: "Revision: diff"$') 'render quotes the verified name field'
    Check ($plain -match '(?m)^description: "Reviews a frozen change before approval"$') 'render quotes the verified description field'
    Check ($plain -notmatch '- motivo:|- fecha:|- contextos:') 'render omits Harpe metadata'
    Check ($plain -match '<!-- harpe:skills:[a-z0-9-]+:[0-9a-f]{12} -->') 'render has a self-checking seal'
    Check ($plain -match 'Lee el diff completo antes de pensar') 'render carries the full body only on demand'

    $index = (Run @('skills', '--dir', $store, 'registry', '--context', 'rust')).Text | ConvertFrom-Json
    Check (@($index).Count -eq 1 -and $index[0].description -eq 'Reviews a frozen change before approval') 'registry exposes descriptions'
    Check (@($index).Count -eq 1 -and $index[0].body_chars -gt 30) 'registry reports body size'
    Check (-not ($index | ConvertTo-Json -Compress).Contains('Lee el diff completo')) 'registry omits full bodies'
    $all = (Run @('skills', '--dir', $store, 'registry', '--context', 'general')).Text
    Check (-not ($all -match 'Reviews a frozen change')) 'general context loads neither skill'

    Push-Location $repo
    try {
        $plan = Run @('skills', '--dir', $store, 'install', '--context', 'rust')
        Check ($plan.Code -eq 0 -and $plan.Text -match '"target"') 'dry run prints a JSON plan'
        $target = Join-Path $repo ('.opencode/skills/' + $entry.id + '/SKILL.md')
        Check (-not (Test-Path $target)) 'dry run writes no skill file'

        Check ((Run @('skills', '--dir', $store, 'install', '--context', 'rust', '--apply')).Code -eq 0) 'install --apply succeeds'
        Check (Test-Path $target) 'install writes .opencode/skills/<id>/SKILL.md'
        $installed = [System.IO.File]::ReadAllText($target, (Utf8))
        Check ($installed -match '(?m)^name: "Revision: diff"$' -and $installed -match '(?m)^description: "Reviews a frozen change before approval"$') 'the installed file carries the rendered frontmatter'
        Check ($installed -match 'Lee el diff completo antes de pensar' -and $installed -notmatch '- motivo:|- fecha:') 'the installed file carries the rendered body only'
        $head = @((($installed -replace "`r", '') -split "`n") | Select-Object -First 4)
        Check ($head.Count -eq 4 -and $head[0] -eq '---' -and $head[3] -eq '---') 'frontmatter has only the verified fields'
        Check (-not (Test-Path ($target + '.harpe-backup'))) 'a clean first install needs no backup'

        $before = $installed
        Check ((Run @('skills', '--dir', $store, 'install', '--context', 'rust', '--apply')).Code -eq 0) 'a second install is allowed'
        Check (([System.IO.File]::ReadAllText($target, (Utf8))) -eq $before) 'the second install is idempotent'
        $backup = $target + '.harpe-backup'
        Check (Test-Path $backup) 'a backup was written before the first overwrite'
        Check (([System.IO.File]::ReadAllText($backup, (Utf8))) -eq $before) 'the backup holds the first generated version'

        $edited = $before -replace 'pensar', 'escrito a mano'
        [System.IO.File]::WriteAllText($target, $edited, (Utf8))
        Check ((Run @('skills', '--dir', $store, 'install', '--context', 'rust', '--apply')).Code -ne 0) 'a hand edit is not overwritten silently'
        Check (([System.IO.File]::ReadAllText($target, (Utf8))) -eq $edited) 'the hand edit is still on disk'
        Check ((Run @('skills', '--dir', $store, 'install', '--context', 'rust', '--apply', '--force')).Code -eq 0) 'force replaces a hand edit'
        Check (([System.IO.File]::ReadAllText($target, (Utf8))) -eq $before) 'the forced file is the generated one'
        Check (([System.IO.File]::ReadAllText($backup, (Utf8))) -eq $before) 'the first backup is preserved'

        [System.IO.File]::WriteAllText($target, '# SKILL.md ajeno', (Utf8))
        Check ((Run @('skills', '--dir', $store, 'install', '--context', 'rust', '--apply')).Code -ne 0) 'a foreign SKILL.md is refused'
        Check (([System.IO.File]::ReadAllText($target, (Utf8))) -eq '# SKILL.md ajeno') 'foreign content is unchanged'
        Check ((Run @('skills', '--dir', $store, 'install', '--context', 'rust', '--apply', '--force')).Code -eq 0) 'force replaces a foreign file with a backup'

        $sshBefore = [System.IO.File]::ReadAllText((Join-Path $repo '.ssh/config'))
        Check ((Run @('skills', '--dir', $store, 'install', '--context', 'rust', '--dir', '.ssh/skills', '--apply', '--allow-outside')).Code -ne 0) 'a sensitive skill root is denied'
        Check (([System.IO.File]::ReadAllText((Join-Path $repo '.ssh/config'))) -eq $sshBefore) 'the sensitive file is untouched'

        $outsideInstall = Run @('skills', '--dir', $store, 'install', '--context', 'rust', '--dir', $outside, '--apply')
        Check ($outsideInstall.Code -ne 0) 'an outside skill root needs confirmation'
        Check ((Run @('skills', '--dir', $store, 'install', '--context', 'rust', '--dir', $outside, '--apply', '--allow-outside')).Code -eq 0) '--allow-outside acknowledges a deliberate root'
        Check (Test-Path (Join-Path $outside ($entry.id + '/SKILL.md'))) 'the deliberate root receives the skill'

        Check ((Run @('skills', '--dir', $store, 'install', '--context', 'rust', '--agent', 'claude')).Code -ne 0) 'unverified agents need an explicit root'
        Check ((Run @('skills', '--dir', $store, 'add', '--title', 'Fuga', '--description', 'Con secreto', `
            '--why', 'Sobrevive', '--context', 'rust', '--body', 'HARPE_API_KEY=abc123')).Code -ne 0) 'secret-like skills are rejected before writing'
    } finally {
        Pop-Location
    }

    $headAfter = & git -C $RepoRoot rev-parse HEAD
    $agentsHashAfter = (Get-FileHash (Join-Path $RepoRoot 'AGENTS.md') -Algorithm SHA256).Hash
    Check ($headBefore -eq $headAfter) 'no commit was created'
    Check ($agentsHashBefore -eq $agentsHashAfter) 'the repository AGENTS.md was not touched'
    Check ((Test-Path (Join-Path $RepoRoot '.opencode/plugins')) -eq $pluginsBefore) 'no plugin was installed'
    Check ((Test-Path $realSkills) -eq $skillsBefore) 'no skill was written into the real repository'

    Check ((Run @('skills', '--help')).Code -eq 0) 'harpe skills --help'
    Check ((Run @('skills', 'install', '--help')).Code -eq 0) 'harpe skills install --help'
    Check ((Run @('skills', 'registry', '--help')).Code -eq 0) 'harpe skills registry --help'
} finally {
    if (Test-Path $work) { Remove-Item -Path $work -Recurse -Force }
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'SKILLS CHECK OK'
exit 0
