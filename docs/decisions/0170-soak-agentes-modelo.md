# 0170 - Soak de agentes y modelo local (W2)

Fecha: 2026-12-07
Estado: **en ejecución** (soak de 60 min)

## Contexto

W2 pide "6+ agentes y un proceso de modelo local sin deriva de memoria ni
buffers" con "1 h de soak con métricas". El producto ya tiene
`scripts/soak-agents.ps1` (6 agentes reales en un daemon privado) y
`scripts/soak.ps1` (6 sesiones `cmd`), pero ninguno incluye un modelo local.

Esta máquina tiene `llama-server` (llama.cpp) y un GGUF de Gemma 4 E2B en la
caché de Hugging Face; no hace falta descargar nada.

## Método

- **Daemon privado**: `harpe server serve --pipe \\.\pipe\harpe-soakagents-<id>`;
  nunca se toca el daemon del usuario.
- **6 agentes reales**: 2 `claude`, 2 `codex`, 2 `opencode --standalone` vía
  `scripts/soak-agents.ps1 -Minutes 60 -IntervalSeconds 30`. Cada 30 s hace un
  ping visible (`HARPEPING`) a cada panel **sin Enter**, así hay redibujo y no
  un turno de modelo.
- **Modelo local**: `llama-server -m <gemma-4-E2B Q4_K_XL.gguf> --host
  127.0.0.1 --port 18081 -c 512 -t 4`, en CPU. Se muestrea su working set cada
  30 s y se le manda un `/completion` mínimo (`n_predict=8`) cada 5 min para
  ejercitarlo.
- **Métricas**:
  - working set del daemon (MB) cada 30 s;
  - `total_bytes` por sesión (monótono) y liveness 6/6;
  - working set del modelo (MB) cada 30 s;
  - CSV en `target/w2-model.csv` y salida del soak en `target/w2-soak.log`.
- **Criterio de pase** (el de `soak-agents.ps1`): 6/6 vivas, contadores
  monótonos, WS final ≤ inicial + 16 MB, máximo ≤ 512 MB y rango ≤ 64 MB.
  Para el modelo: deriva ≤ 128 MB y máximo ≤ 4096 MB.

## Smoke (2 min)

Antes del soak completo, una corrida de 2 min:

- 6/6 agentes vivos, `ws=15 MB` estable en las 4 muestras, bytes monótonos
  (34.344 → 34.762).
- `llama-server` cargó el GGUF y respondió `/health` 200; WS inicial 1.894 MB.

## Resultado del soak de 60 min

Corrida completa (18:53 → 19:53), daemon privado con 6 agentes reales y
`llama-server` con Gemma 4 E2B Q4:

- **Agentes**: 6/6 vivos al final, 0 muertes; 113 muestras, 678 pings.
- **Daemon**: working set **15,2 MB** plano (mín = máx = 15,2), muy por debajo
  del límite de 512 MB.
- **Contadores**: `total_bytes` monótono, 59.447 → 89.224, 0 regresiones.
- **Modelo**: 120 muestras; pico **1.767,1 MB** con inicial 1.761,3 MB (sin
  crecimiento por encima del inicio); 10 completions OK, 0 errores. El working
  set final cayó a 115,2 MB porque Windows recortó las páginas del GGUF al
  quedar ocioso, no por una fuga.
- **Veredicto**: `SOAK_AGENTS OK` (fixture
  `crates/harpe-server/fixtures/soak_agents.json`) y **W2 OK**.

Nota de herramienta: el wrapper local marcó `W2 FAIL` por dos falsos negativos
del propio wrapper (leyó `ExitCode` como nulo al cerrar el hijo y trató la
caída del working set del modelo como deriva). El veredicto válido es el del
soak y la serie de muestras.

## Límites

- El modelo corre en CPU y no se usa para turnos reales de los agentes: W2 mide
  el proceso y el cockpit, no la calidad del modelo.
- No se prueba ConHost ni una segunda máquina (eso es W1/D3).
