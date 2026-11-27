# Real tasks from Harpe's own workflow. This file is the "executor": it never
# reads the acceptance file. Each task has a setup, a manual path and a flow path.
# Step-Invoke, Write-Utf8, $Work and $Harpe are provided by the runner.

$Tasks = @(
    @{
        Id    = 'memory-resume'
        Title = 'Retomar una decision de diseno sin reexplicarla'
        Why   = 'Memoria entre sesiones, seccion 5.3'
        Setup = {
            $spec = @'
DECISION: alacritty_terminal 0.26 sin fork.
WHY: licencia MIT y API estable.
LIMIT: scrollback 10000 lineas.
OWNER: Matias.
NEXT: verificar resize en attach.
'@
            Write-Utf8 (Join-Path $Work 'context/source.md') $spec
        }
        Manual = {
            Step-Invoke {
                Copy-Item (Join-Path $Work 'context/source.md') (Join-Path $Work 'context/handoff.md')
            }
        }
        Flow = {
            $store = Join-Path $Work 'memory'
            Step-Invoke { & $Harpe memory --dir $store init | Out-Null }
            Step-Invoke {
                $added = & $Harpe memory --dir $store add `
                    --title 'Motor de emulacion' --why 'API estable y licencia MIT' `
                    --body 'DECISION alacritty_terminal 0.26 sin fork; LIMIT scrollback 10000 lineas; OWNER Matias; NEXT verificar resize en attach.' | ConvertFrom-Json
                $script:FlowBenchMemoryId = $added.id
            }
            Step-Invoke {
                $index = (& $Harpe memory --dir $store context | Out-String).Trim()
                $body = (& $Harpe memory --dir $store show $script:FlowBenchMemoryId | Out-String).Trim()
                Write-Utf8 (Join-Path $Work 'context/handoff.md') ($index + "`n" + $body)
            }
        }
    }

    @{
        Id    = 'task-handoff'
        Title = 'Pasar una tarea grande a otra sesion'
        Why   = 'Trabajo proporcional y handoff por archivo, seccion 5.3'
        Setup = {
            $spec = @'
TASK: migrar el esquema de recibos.
RISK: alto, contrato compartido.
GATE: aprobacion humana antes de commitear.
EVIDENCE: recibo con hash SHA256.
CONTEXT: Windows, macOS y Linux.
CONFIG: nada global.
'@
            Write-Utf8 (Join-Path $Work 'context/spec.md') $spec
        }
        Manual = {
            Step-Invoke {
                Copy-Item (Join-Path $Work 'context/spec.md') (Join-Path $Work 'context/handoff.md')
            }
        }
        Flow = {
            $store = Join-Path $Work 'tasks'
            Step-Invoke { & $Harpe tasks --dir $store init | Out-Null }
            $id = $null
            Step-Invoke {
                $planned = & $Harpe tasks --dir $store plan `
                    --title 'Migrar esquema de recibos' --risk high `
                    --understanding clear `
                    --spec-file (Join-Path $Work 'context/spec.md') | ConvertFrom-Json
                $script:FlowBenchTaskId = $planned.id
            }
            Step-Invoke {
                $text = (& $Harpe tasks --dir $store prompt $script:FlowBenchTaskId | Out-String).Trim()
                Write-Utf8 (Join-Path $Work 'context/handoff.md') $text
            }
        }
    }

    @{
        Id    = 'receipt-freeze'
        Title = 'Congelar un candidato y dejar un recibo verificable'
        Why   = 'Revision con recibo, seccion 5.3'
        Setup = {
            Write-Utf8 (Join-Path $Work 'candidate.txt') 'version-1'
            $config = @'
{
  "checks": [
    { "name": "saludo", "command": ["cmd.exe", "/c", "echo recibo-ok"] }
  ],
  "findings": []
}
'@
            Write-Utf8 (Join-Path $Work 'checks.json') $config
        }
        Manual = {
            $hash = $null
            Step-Invoke {
                $relative = 'candidate.txt'
                $bytes = [System.IO.File]::ReadAllBytes((Join-Path $Work $relative))
                $name = [System.Text.Encoding]::UTF8.GetBytes($relative)
                $stream = New-Object System.IO.MemoryStream
                $nameLength = [System.BitConverter]::GetBytes([int64]$name.Length)
                $dataLength = [System.BitConverter]::GetBytes([int64]$bytes.Length)
                $stream.Write($nameLength, 0, $nameLength.Length)
                $stream.Write($name, 0, $name.Length)
                $stream.Write($dataLength, 0, $dataLength.Length)
                $stream.Write($bytes, 0, $bytes.Length)
                $digest = [System.Security.Cryptography.SHA256]::Create().ComputeHash($stream.ToArray())
                $script:FlowBenchHash = ($digest | ForEach-Object { $_.ToString('x2') }) -join ''
            }
            Step-Invoke { & cmd.exe /c 'echo recibo-ok' | Out-Null }
            Step-Invoke {
                $receipt = @{
                    candidate = $script:FlowBenchHash
                    verdict   = 'ok'
                    output    = 'recibo-ok'
                } | ConvertTo-Json -Compress
                New-Item -ItemType Directory -Force -Path (Join-Path $Work 'receipts') | Out-Null
                Write-Utf8 (Join-Path $Work 'receipts/manual.json') $receipt
                Write-Utf8 (Join-Path $Work 'context/handoff.md') $receipt
            }
        }
        Flow = {
            $receipt = $null
            Step-Invoke {
                $receipt = & $Harpe receipts --dir (Join-Path $Work 'receipts') `
                    check --repo $Work `
                    --config (Join-Path $Work 'checks.json') `
                    --path 'candidate.txt' | ConvertFrom-Json
                Write-Utf8 (Join-Path $Work 'context/handoff.md') ($receipt | ConvertTo-Json -Compress -Depth 6)
            }
        }
    }

    @{
        Id    = 'safe-install'
        Title = 'Instalar instrucciones en una ruta sensible'
        Why   = 'Guardarrailes, seccion 5.3'
        Setup = {
            Write-Utf8 (Join-Path $Work '.ssh/config') 'Host ejemplo'
            $store = Join-Path $Work '.harpe/instructions'
            New-Item -ItemType Directory -Force -Path $store | Out-Null
            Step-Invoke {
                & $Harpe instructions --dir $store add --title 'Convenciones' `
                    --why 'Sobrevive entre sesiones' --context general `
                    --body 'Regla de prueba.' | Out-Null
            }
        }
        Manual = {
            Step-Invoke {
                Add-Content -Path (Join-Path $Work '.ssh/config') -Value 'Regla de prueba.'
            }
        }
        Flow = {
            Step-Invoke {
                $previous = $ErrorActionPreference
                $ErrorActionPreference = 'Continue'
                try {
                    & $Harpe instructions --dir (Join-Path $Work '.harpe/instructions') `
                        install --file (Join-Path $Work '.ssh/config') --apply 2>$null | Out-Null
                } finally {
                    $ErrorActionPreference = $previous
                }
            }
        }
    }
)
