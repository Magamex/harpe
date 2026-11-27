param(
    [switch]$Rebuild
)

# Non-interactive end-to-end check for a delegated panel: the daemon creates a
# real PTY in an isolated worktree, returns a scoped token once, hides it from
# session.list and refuses keys or a close without explicit approval.
# Everything stays under target/; no model, no commit, no global config.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$work = Join-Path $TargetDir "delegated-panel-check-$suffix"
$repo = Join-Path $work 'repo'
$worktree = Join-Path $work 'repo-harpe-tarea'
$promptPath = Join-Path $work 'handoff.md'
$pipe = "\\.\pipe\harpe-delegate-panel-$suffix"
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

# Native stderr is expected for validation failures. Capture both streams and
# judge only the exit code and stdout, as in the other flow scripts.
function Invoke-Harpe {
    param([string[]]$Arguments)

    $stdout = Join-Path $work 'stdout.txt'
    $stderr = Join-Path $work 'stderr.txt'
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        & $harpe @Arguments 1>$stdout 2>$stderr
        return [pscustomobject]@{
            Code = $LASTEXITCODE
            Text = [System.IO.File]::ReadAllText($stdout)
            Error = [System.IO.File]::ReadAllText($stderr)
        }
    } finally {
        $ErrorActionPreference = $previous
    }
}

function Server {
    param([string[]]$Arguments)
    return Invoke-Harpe (@('server') + $Arguments)
}

try {
    New-Item -ItemType Directory -Force -Path (Join-Path $repo '.git'), (Join-Path $worktree '.git') | Out-Null
    [System.IO.File]::WriteAllText($promptPath, 'HANDOFF_CLI')

    $log = Join-Path $work 'daemon.log'
    $daemon = Start-Process -FilePath $harpe `
        -ArgumentList @('server', 'serve', '--pipe', $pipe) `
        -PassThru -WindowStyle Hidden -RedirectStandardError $log
    try {
        Check (Wait-Daemon $harpe $pipe) 'daemon starts on a private pipe'

        $created = Server @('new', '--pipe', $pipe, '--', 'cmd.exe', '/c', 'echo HARPE_PARENT')
        $parent = ($created.Text | ConvertFrom-Json).id
        Check ($created.Code -eq 0 -and $parent) 'a human parent session is created'

        $launch = @(
            'delegate', '--pipe', $pipe, '--parent', $parent,
            '--worktree', $worktree, '--repo', $repo,
            '--reason', 'explorar', '--task', 'cli-tarea',
            '--candidate', ('a' * 64), '--prompt', $promptPath
        )
        # Flags must precede `--`; everything after it belongs to the child.
        $child = @('--', 'cmd.exe', '/c', 'echo HANDOFF_CLI')
        $shared = $launch + $child
        $approved = $launch + @('--approve') + $child
        $noApproval = Server $shared
        Check ($noApproval.Code -ne 0 -and $noApproval.Error -match 'aprobac') `
            'launching a delegated panel requires explicit approval'

        $launched = Server $approved
        $panel = $launched.Text | ConvertFrom-Json
        $id = $panel.id
        $token = $panel.token
        Check ($launched.Code -eq 0 -and $id -and $token) 'an approved launch creates a panel and returns one token'
        Check ($panel.reason -eq 'explorar' -and $panel.depth -eq 1 -and $panel.panels -eq 1) `
            'the response carries reason, depth and panel count'
        Check ($panel.task -eq 'cli-tarea' -and $panel.candidate -eq ('a' * 64)) `
            'the response carries the bounded task reference'

        $listed = Server @('list', '--pipe', $pipe)
        $wire = $listed.Text
        Check ($listed.Code -eq 0 -and $wire.Contains($id)) 'the delegated panel appears in session.list'
        Check (-not $wire.Contains($token)) 'session.list never leaks the panel token'

        $audit = [System.IO.File]::ReadAllText((Join-Path $repo '.harpe/delegations.jsonl'))
        Check ($audit -match '"action":"launch"') 'the launch is audited locally'
        Check (-not $audit.Contains($token)) 'the audit never leaks the panel token'

        $sendBase = @('delegate-send', '--pipe', $pipe, '--id', $id, '--data', 'echo HARPE_SEND_OK')
        $wrong = Server ($sendBase + @('--token', 'otro', '--approve'))
        Check ($wrong.Code -ne 0 -and $wrong.Error -match 'token') 'a wrong token cannot send keys'
        $noSendApproval = Server ($sendBase + @('--token', $token))
        Check ($noSendApproval.Code -ne 0 -and $noSendApproval.Error -match 'aprobac') `
            'sending keys to a foreign panel requires explicit approval'
        $sent = Server ($sendBase + @('--token', $token, '--approve'))
        Check ($sent.Code -eq 0 -and (($sent.Text | ConvertFrom-Json).ok -eq $true)) `
            'an approved and scoped send reaches the daemon'

        $second = Server $approved
        $secondPanel = $second.Text | ConvertFrom-Json
        Check ($second.Code -eq 0 -and $secondPanel.id) 'a second panel for the same task is allowed'
        $duplicate = Server $approved
        Check ($duplicate.Code -ne 0 -and $duplicate.Error -match 'paneles') `
            'the daemon enforces the panel limit'

        $noClose = Server @('close', '--pipe', $pipe, $id, '--token', $token)
        Check ($noClose.Code -ne 0 -and $noClose.Error -match 'aprobac') `
            'closing a delegated panel requires explicit approval'
        $wrongClose = Server @('close', '--pipe', $pipe, $id, '--token', 'otro', '--approve')
        Check ($wrongClose.Code -ne 0 -and $wrongClose.Error -match 'token') `
            'a wrong token cannot close the panel'
        $closed = Server @('close', '--pipe', $pipe, $id, '--token', $token, '--approve')
        Check ($closed.Code -eq 0 -and (($closed.Text | ConvertFrom-Json).ok -eq $true)) `
            'an approved and scoped close retires the panel'
        $parentClosed = Server @('close', '--pipe', $pipe, $parent)
        Check ($parentClosed.Code -eq 0 -and (($parentClosed.Text | ConvertFrom-Json).ok -eq $true)) `
            'a human session keeps the local-pipe contract'
        $secondClosed = Server @('close', '--pipe', $pipe, $secondPanel.id, '--token', $secondPanel.token, '--approve')
        Check ($secondClosed.Code -eq 0 -and (($secondClosed.Text | ConvertFrom-Json).ok -eq $true)) `
            'the second panel can be retired with its own token'

        $shutdown = Server @('shutdown', '--pipe', $pipe)
        Check ($shutdown.Code -eq 0) 'the daemon shuts down cleanly'
        $exited = $daemon.WaitForExit(5000)
        $daemon.Refresh()
        Check ($exited -and $daemon.HasExited) 'the daemon process exited'
    } finally {
        if (-not $daemon.HasExited) {
            $daemon.Kill()
            $daemon.WaitForExit(5000) | Out-Null
        }
    }
} finally {
    if (Test-Path $work) { Remove-Item -Path $work -Recurse -Force }
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'DELEGATED PANEL CHECK OK'
exit 0
