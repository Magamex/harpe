param(
    [switch]$Rebuild
)

# Non-interactive end-to-end check for `harpe tasks`. It writes only under
# target/ and uses its own directory, so it never touches the user's tasks.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$dir = Join-Path $TargetDir ("tasks-check-" + [guid]::NewGuid().ToString('N'))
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

try {
    New-Item -ItemType Directory -Force -Path $TargetDir | Out-Null
    Write-Host "tasks check on $dir"

    $path = & $harpe tasks --dir $dir init
    Check ($LASTEXITCODE -eq 0 -and (Test-Path (Join-Path $dir '.gitkeep'))) 'tasks init'

    $small = & $harpe tasks --dir $dir plan `
        --title 'Corregir un typo' --understanding clear --risk low `
        --resumable true --spec 'Cambiar Colour por Color.' | ConvertFrom-Json
    Check ($LASTEXITCODE -eq 0 -and $small.size -eq 'small') 'small task is classified small'
    Check ($null -eq $small.id -and $null -eq $small.path) 'small task has no document'
    Check ($small.prompt -match 'Corregir un typo' -and $small.prompt -match 'Colour') 'small task keeps the prompt direct'
    $empty = & $harpe tasks --dir $dir list | ConvertFrom-Json
    Check (@($empty).Count -eq 0) 'small task leaves no files'

    $large = & $harpe tasks --dir $dir plan `
        --title 'Migrar el esquema' --understanding unclear --risk high `
        --resumable false --spec 'Especificacion con detalle.' | ConvertFrom-Json
    Check ($LASTEXITCODE -eq 0 -and $large.size -eq 'large' -and $large.id) 'large task gets a document'
    $file = Join-Path $dir ($large.id + '.md')
    Check (Test-Path $file) 'document is a plain markdown file'
    Check (-not ($large.prompt -match 'Especificacion con detalle.')) 'handoff does not paraphrase the spec'
    Check ($large.prompt -match [regex]::Escape($file)) 'handoff points to the document'

    $raw = Get-Content -Path $file -Raw
    Check ($raw -match '# Migrar el esquema') 'document has the title'
    Check ($raw -match '- fecha: \d{4}-\d{2}-\d{2}') 'document has a date'
    Check ($raw -match '- tamaño: grande' -and $raw -match '- riesgo: alto') 'document records the classification'
    Check ($raw -match '## Avance' -and $raw -match '## Pendiente') 'document has hand-editable sections'

    # Edit by hand, as a person would: no index to rebuild.
    $edited = $raw.Replace('## Avance', "## Avance`n`n- ya revise el formato")
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($file, $edited, $utf8NoBom)
    $shown = & $harpe tasks --dir $dir show $large.id
    Check ($LASTEXITCODE -eq 0 -and ($shown -join "`n") -match 'ya revise el formato') 'hand edit is visible without an index'

    # Windows PowerShell 5.1 writes a BOM with `Set-Content -Encoding UTF8`.
    $bomRaw = Get-Content -Path $file -Raw
    $bomEdited = $bomRaw.Replace('# Migrar el esquema', '# Migrar el esquema (BOM)')
    $utf8Bom = New-Object System.Text.UTF8Encoding($true)
    [System.IO.File]::WriteAllText($file, $bomEdited, $utf8Bom)
    $listed = & $harpe tasks --dir $dir list | ConvertFrom-Json
    Check ($LASTEXITCODE -eq 0 -and @($listed).Count -eq 1) 'list finds the hand-edited document'
    Check ($listed[0].title -eq 'Migrar el esquema (BOM)') 'powershell UTF-8 BOM edit is readable'

    $updated = & $harpe tasks --dir $dir update $large.id `
        --advance 'probe la migracion' --pending 'falta revisar el rollback'
    Check ($LASTEXITCODE -eq 0 -and ($updated -join "`n") -match 'probe la migracion') 'update appends to advance'
    Check (($updated -join "`n") -match 'falta revisar el rollback') 'update appends to pending'

    $prompt = & $harpe tasks --dir $dir prompt $large.id
    Check ($LASTEXITCODE -eq 0 -and ($prompt -join "`n") -match [regex]::Escape($file)) 'prompt regenerates from the document'

    try { & $harpe tasks --dir $dir show '../secret' 2>&1 | Out-Null } catch { }
    Check ($LASTEXITCODE -ne 0) 'ids cannot escape the task directory'

    try {
        & $harpe tasks --dir $dir plan --title 'Tarea' --risk low --understanding clear `
            --spec 'API_KEY=abc123' 2>&1 | Out-Null
    } catch { }
    Check ($LASTEXITCODE -ne 0) 'secret-like specifications are rejected'

    $longTitle = 'x' * 121
    try {
        & $harpe tasks --dir $dir plan --title $longTitle --risk low --understanding clear `
            --spec 'Detalle.' 2>&1 | Out-Null
    } catch { }
    Check ($LASTEXITCODE -ne 0) 'overlong titles are rejected before writing'

    & $harpe tasks --help 2>$null | Out-Null
    Check ($LASTEXITCODE -eq 0) 'harpe tasks --help'
} finally {
    if (Test-Path $dir) { Remove-Item -Path $dir -Recurse -Force }
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'TASKS CHECK OK'
exit 0
