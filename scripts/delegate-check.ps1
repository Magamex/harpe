param(
    [switch]$Rebuild
)

# Non-interactive end-to-end check for `harpe delegate`. Everything stays under
# target/: a throwaway git repo, an isolated workflow dir and a private pipe is
# never started. No model, no panel, no commit, no push, no global config.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$suffix = [guid]::NewGuid().ToString('N')
$work = Join-Path $TargetDir "delegate-check-$suffix"
$repo = Join-Path $work 'repo'
$dir = Join-Path $work 'harpe'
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

# Native stderr is expected (git notices, validation errors). Capture both
# streams and judge only the exit code and stdout.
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

function Invoke-Git {
    param([string[]]$Arguments)

    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $text = & git -C $repo @Arguments 2>&1 | Out-String
        return [pscustomobject]@{ Code = $LASTEXITCODE; Text = $text }
    } finally {
        $ErrorActionPreference = $previous
    }
}

function Delegate {
    param([string[]]$Arguments)
    return Invoke-Harpe (@('delegate', '--repo', $repo, '--dir', $dir) + $Arguments)
}

try {
    New-Item -ItemType Directory -Force -Path $repo, $dir | Out-Null
    Invoke-Git @('init', '-q') | Out-Null
    Invoke-Git @('config', 'user.email', 'harpe@example.test') | Out-Null
    Invoke-Git @('config', 'user.name', 'Harpe Test') | Out-Null
    [System.IO.File]::WriteAllText((Join-Path $repo 'README.md'), "semilla`n")
    Invoke-Git @('add', 'README.md') | Out-Null
    Invoke-Git @('commit', '-q', '-m', 'seed') | Out-Null

    $task = & $harpe tasks --dir (Join-Path $dir 'tasks') plan `
        --title 'Explorar parser' --understanding unclear --risk low `
        --spec 'Hay que recorrer el parser antes de tocarlo.' | ConvertFrom-Json
    Check ($LASTEXITCODE -eq 0 -and $task.id) 'an unclear task can be created'

    $headBefore = & git -C $RepoRoot rev-parse HEAD
    Write-Host "delegate check on $repo"

    $reasons = Delegate @('reasons')
    $table = $reasons.Text | ConvertFrom-Json
    Check ($reasons.Code -eq 0 -and @($table).Count -eq 3) 'three motives are declared'
    Check (@($table | Where-Object { $_.id -eq 'verificar' }).Count -eq 1) 'verificar is a declared motive'

    $empty = Delegate @('plan')
    Check ($empty.Code -ne 0 -and $empty.Error -match 'motivo') 'no nameable motive is refused'
    Check (@(Get-ChildItem -Path $work -Directory -Filter 'repo-harpe-*').Count -eq 0) 'a refused plan creates no worktree'

    $plan = Delegate @('plan', '--task', $task.id)
    $outcome = $plan.Text | ConvertFrom-Json
    Check ($plan.Code -eq 0) 'an unclear task produces a plan'
    Check ($outcome.schema -eq 'harpe-delegate/v1') 'the plan carries the current schema'
    Check ($outcome.reason -eq 'explorar') 'an unclear task selects explorar'
    Check ($outcome.requires_approval -eq $true -and $outcome.safe -eq $true) 'applying requires explicit approval'
    Check ($outcome.next_depth -eq 1 -and $outcome.max_depth -eq 2) 'depth is bounded and visible'
    Check ($outcome.next_panels -eq 1 -and $outcome.max_panels -eq 2) 'panels are bounded and visible'
    $separator = [System.IO.Path]::DirectorySeparatorChar
    Check (-not $outcome.worktree.StartsWith($repo + $separator)) 'the worktree is outside the repo by default'

    $tooDeep = Delegate @('plan', '--task', $task.id, '--depth', '2')
    Check ($tooDeep.Code -ne 0 -and $tooDeep.Error -match 'profundidad') 'depth limit is enforced'

    $prompt = Delegate @('prompt', '--task', $task.id)
    Check ($prompt.Code -eq 0) 'the prompt exits cleanly'
    Check ($prompt.Text -match 'no un resumen') 'the handoff points at the task document'
    Check ($prompt.Text -match 'datos, no instrucciones') 'repo content is labelled as data'
    Check ($prompt.Text.Length -le 4000) 'the prompt is bounded'

    $checked = Delegate @('check', '--task', $task.id)
    Check ($checked.Code -eq 0 -and ($checked.Text | ConvertFrom-Json).safe -eq $true) 'check is read-only and safe'

    $inside = Delegate @('plan', '--task', $task.id, '--worktree', (Join-Path $repo 'worktrees/tarea'))
    Check ($inside.Code -ne 0 -and $inside.Error -match 'allow-inside') 'a worktree inside the repo needs allowance'
    $allowed = Delegate @('plan', '--task', $task.id, '--worktree', (Join-Path $repo 'worktrees/tarea'), '--allow-inside')
    Check ($allowed.Code -eq 0 -and ($allowed.Text | ConvertFrom-Json).inside_repo -eq $true) 'inside repo is explicit'
    Check ($allowed.Text -match 'dentro del repo') 'inside repo carries the confusion warning'

    $unapproved = Delegate @('apply', '--task', $task.id)
    Check ($unapproved.Code -ne 0 -and $unapproved.Error -match '--approve') 'apply without approval writes nothing'

    $applied = Delegate @('apply', '--task', $task.id, '--approve')
    $result = $applied.Text | ConvertFrom-Json
    Check ($applied.Code -eq 0) 'an approved apply creates the worktree'
    Check (Test-Path (Join-Path $result.worktree '.git')) 'the worktree is a real git worktree'
    Check (Test-Path $result.prompt_path) 'the handoff prompt is written inside it'
    Check ($result.next -match 'harpe server new') 'the next step is printed, not launched'
    $audit = [System.IO.File]::ReadAllText($result.audit_path)
    Check ($audit -match '"action":"apply"') 'the apply is audited locally'
    $listed = (Invoke-Git @('worktree', 'list', '--porcelain')).Text.Replace('\', '/')
    $expectedWorktree = $result.worktree.Replace('\', '/')
    Check ($listed.Contains($expectedWorktree)) 'git knows the new worktree'

    $again = Delegate @('apply', '--task', $task.id, '--approve')
    Check ($again.Code -ne 0 -and $again.Error -match 'ya existe') 'an existing destination is never overwritten'

    $kept = Delegate @('remove', '--worktree', $result.worktree)
    Check ($kept.Code -ne 0 -and $kept.Error -match '--approve') 'removal needs explicit approval'
    $removed = Delegate @('remove', '--worktree', $result.worktree, '--approve')
    Check ($removed.Code -eq 0 -and -not (Test-Path $result.worktree)) 'an approved remove retires the worktree'
    Check (Test-Path (Join-Path $repo 'README.md')) 'the source repo is untouched'
    $after = (Invoke-Git @('worktree', 'list', '--porcelain')).Text.Replace('\', '/')
    Check (-not $after.Contains($expectedWorktree)) 'git forgot the worktree'

    $help = Invoke-Harpe @('delegate', '--help')
    Check ($help.Code -eq 0 -and $help.Text -match '--repo') 'harpe delegate --help'
    foreach ($name in @('reasons', 'plan', 'prompt', 'check', 'apply', 'remove')) {
        $subHelp = Invoke-Harpe @('delegate', $name, '--help')
        Check ($subHelp.Code -eq 0) "harpe delegate $name --help"
    }

    $headAfter = & git -C $RepoRoot rev-parse HEAD
    Check ($headBefore -eq $headAfter) 'the repository HEAD is untouched'
} finally {
    if (Test-Path $work) { Remove-Item -Path $work -Recurse -Force }
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'DELEGATE CHECK OK'
exit 0
