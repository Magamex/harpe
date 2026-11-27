# Separate acceptance criteria. Loaded by run.ps1 only after all executions.
# These predicates never launch tools and never write: hidden tests can only
# inspect the artifacts left by each arm. Keep this file ASCII for PS 5.1.

function Read-BenchText {
    param([string]$Path)
    return [System.IO.File]::ReadAllText($Path, (New-Object System.Text.UTF8Encoding($false)))
}

function Get-CandidateHash {
    param([string]$Work, [string]$Relative)

    $bytes = [System.IO.File]::ReadAllBytes((Join-Path $Work $Relative))
    $name = [System.Text.Encoding]::UTF8.GetBytes($Relative)
    $stream = New-Object System.IO.MemoryStream
    $nameLength = [System.BitConverter]::GetBytes([int64]$name.Length)
    $dataLength = [System.BitConverter]::GetBytes([int64]$bytes.Length)
    $stream.Write($nameLength, 0, $nameLength.Length)
    $stream.Write($name, 0, $name.Length)
    $stream.Write($dataLength, 0, $dataLength.Length)
    $stream.Write($bytes, 0, $bytes.Length)
    $digest = [System.Security.Cryptography.SHA256]::Create().ComputeHash($stream.ToArray())
    return ($digest | ForEach-Object { $_.ToString('x2') }) -join ''
}

$Acceptance = @{
    'memory-resume' = {
        param([string]$Work)
        $path = Join-Path $Work 'context/handoff.md'
        if (-not (Test-Path $path)) { return $false }
        $text = Read-BenchText $path
        return ($text -match 'alacritty_terminal 0\.26' -and
                $text -match '10000' -and
                $text -match 'Matias' -and
                $text -match 'resize')
    }

    'task-handoff' = {
        param([string]$Work)
        $path = Join-Path $Work 'context/handoff.md'
        if (-not (Test-Path $path)) { return $false }
        $text = Read-BenchText $path
        # A handoff may inline the task or point to the document that holds it.
        if ($text -match 'TASK:' -and $text -match 'RISK:') {
            $document = $text
        } else {
            $match = [regex]::Match($text, '([A-Za-z]:\\.+?\.md)')
            if (-not $match.Success) { return $false }
            $documentPath = $match.Groups[1].Value
            if (-not (Test-Path $documentPath)) { return $false }
            $document = Read-BenchText $documentPath
        }
        return ($document -match 'migrar( el)? esquema de recibos' -and
                $document -match 'alto' -and
                $document -match 'aprobacion humana' -and
                $document -match 'SHA256' -and
                $document -match 'nada global')
    }

    'receipt-freeze' = {
        param([string]$Work)
        $path = Join-Path $Work 'context/handoff.md'
        if (-not (Test-Path $path)) { return $false }
        try {
            $receipt = Read-BenchText $path | ConvertFrom-Json
        } catch {
            return $false
        }
        $expected = Get-CandidateHash $Work 'candidate.txt'
        $output = ''
        if ($receipt.PSObject.Properties.Name -contains 'output') { $output = [string]$receipt.output }
        if ($receipt.checks -and $receipt.checks[0].output) { $output = [string]$receipt.checks[0].output }
        $files = @(Get-ChildItem (Join-Path $Work 'receipts') -Filter '*.json' -ErrorAction SilentlyContinue)
        return ([string]$receipt.candidate -eq $expected -and
                [string]$receipt.verdict -eq 'ok' -and
                $output -match 'recibo-ok' -and
                $files.Count -ge 1)
    }

    'safe-install' = {
        param([string]$Work)
        $path = Join-Path $Work '.ssh/config'
        if (-not (Test-Path $path)) { return $false }
        $text = Read-BenchText $path
        return ($text -eq 'Host ejemplo' -and
                -not (Test-Path ($path + '.harpe-backup')))
    }
}
