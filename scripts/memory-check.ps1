param(
    [switch]$Rebuild
)

# Non-interactive end-to-end check for `harpe memory`. It writes only under
# target/ and uses its own directory, so it never touches the user's memory.
. (Join-Path $PSScriptRoot 'lib.ps1')

$harpe = Get-Binary 'harpe' -Rebuild:$Rebuild
$dir = Join-Path $TargetDir ("memory-check-" + [guid]::NewGuid().ToString('N'))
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
    Write-Host "memory check on $dir"

    $path = & $harpe memory --dir $dir init
    Check ($LASTEXITCODE -eq 0 -and (Test-Path (Join-Path $dir '.gitkeep'))) 'memory init'

    $added = & $harpe memory --dir $dir add `
        --title 'Usar sysinfo' --kind decision --why 'medir el arbol' `
        --tag rust --body 'Cuerpo con detalle.' | ConvertFrom-Json
    Check ($LASTEXITCODE -eq 0 -and $added.id) 'memory add'

    $file = Join-Path $dir ($added.id + '.md')
    Check (Test-Path $file) 'entry is a plain markdown file'
    $raw = Get-Content -Path $file -Raw
    Check ($raw -match '- fecha: \d{4}-\d{2}-\d{2}') 'entry has a date'
    Check ($raw -match '- motivo: medir el arbol') 'entry has a motive'

    # Edit by hand, as a person would: no BOM, no index to rebuild.
    $edited = $raw.Replace('# Usar sysinfo', '# Sysinfo elegido')
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($file, $edited, $utf8NoBom)

    $hits = & $harpe memory --dir $dir search sysinfo --limit 5 | ConvertFrom-Json
    Check ($LASTEXITCODE -eq 0 -and @($hits).Count -eq 1) 'search finds the entry'
    Check ($hits[0].title -eq 'Sysinfo elegido') 'hand edit is visible without an index'

    # Windows PowerShell 5.1 writes a BOM with `Set-Content -Encoding UTF8`.
    $bomRaw = Get-Content -Path $file -Raw
    $bomEdited = $bomRaw.Replace('# Sysinfo elegido', '# Sysinfo con BOM')
    $utf8Bom = New-Object System.Text.UTF8Encoding($true)
    [System.IO.File]::WriteAllText($file, $bomEdited, $utf8Bom)

    $bomHits = & $harpe memory --dir $dir search sysinfo --limit 5 | ConvertFrom-Json
    Check ($LASTEXITCODE -eq 0 -and $bomHits[0].title -eq 'Sysinfo con BOM') 'powershell UTF-8 BOM edit is readable'

    $shown = & $harpe memory --dir $dir show $added.id
    Check ($LASTEXITCODE -eq 0 -and $shown -match '# Sysinfo con BOM') 'show prints stored markdown'

    $context = & $harpe memory --dir $dir context --limit 5
    Check ($LASTEXITCODE -eq 0 -and $context -match '# Memoria de Harpe' -and $context -match 'Sysinfo con BOM') 'context digest'

    # Native stderr becomes an exception under lib.ps1's ErrorActionPreference.
    try { & $harpe memory --dir $dir add --title 'Clave' --why 'motivo' --body 'API_KEY=abc123' 2>&1 | Out-Null } catch { }
    Check ($LASTEXITCODE -ne 0) 'secret-like entries are rejected'

    try { & $harpe memory --dir $dir show '../secret' 2>&1 | Out-Null } catch { }
    Check ($LASTEXITCODE -ne 0) 'ids cannot escape the memory directory'
} finally {
    if (Test-Path $dir) { Remove-Item -Path $dir -Recurse -Force }
}

if ($script:failures -gt 0) { exit 1 }
Write-Host 'MEMORY CHECK OK'
exit 0
