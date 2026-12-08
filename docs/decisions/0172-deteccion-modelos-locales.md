# 0172 - Detección de modelos locales (O2b)

Fecha: 2026-12-07
Estado: **decidida**; en implementación para 0.8.0

## Contexto

O2 deja `providers.json` declarado y clasifica el endpoint como loopback/LAN/
remoto **sin conectarse**. El pilar "modelos locales de primera clase" pide
detección de Ollama/LM Studio/llama.cpp y configuración en la UI. Esta pieza
agrega la detección, de sólo lectura y sin nube.

El producto no tiene cliente HTTP/TLS; para loopback no hace falta TLS. Se usa
un GET HTTP/1.1 mínimo sobre `TcpStream`, como ya hace el motor CDP.

## Decisión

1. **Comando**: `harpe providers detect [--json]`.
   - No requiere daemon, no escribe archivos, no llama al modelo (sólo lista).
   - Sólo endpoints **loopback**: los defaults y los `endpoint` de
     `providers.json` cuyo host sea `127.0.0.1`, `localhost` o `::1`. Un
     endpoint LAN/remoto se ignora (no se conecta).
2. **Defaults** (si el puerto responde):
   - Ollama: `127.0.0.1:11434`.
   - LM Studio: `127.0.0.1:1234`.
   - llama.cpp: `127.0.0.1:8080`.
3. **Sonda por endpoint**: GET con timeout de 1 s (conexión, lectura y
   escritura), respuesta máxima 64 KiB, `Connection: close`.
   - `GET /api/tags` (Ollama): `models[].name`.
   - `GET /v1/models` (OpenAI-compatible: LM Studio, llama.cpp):
     `data[].id`.
   - Se clasifica el runtime por la forma de la respuesta y el puerto; si
     responde `200` pero no se reconoce, `runtime: "desconocido"` con
     `reachable: true`.
4. **Salida**:
   - Texto: una línea por runtime alcanzable, p. ej.
     `ollama 127.0.0.1:11434 · 3 modelos · llama3.1:8b, qwen2.5:7b, …`.
     Sin ninguno: `sin runtimes locales` (exit 0).
   - JSON, schema `harpe-providers-detect/v1`:
     ```json
     {
       "schema": "harpe-providers-detect/v1",
       "runtimes": [
         {"runtime": "ollama", "endpoint": "127.0.0.1:11434",
          "reachable": true, "models": ["llama3.1:8b"], "error": null}
       ]
     }
     ```
   - Modelos acotados: 50 por runtime, 200 caracteres por nombre; ordenados.
5. **Exit codes**: 0 siempre que la consulta se complete (aunque no haya
   runtimes); 2 si `providers.json` existe y es inválido, con el motivo.
6. **Sin UI todavía**: esta pieza es CLI + módulo. Mostrar el resultado en `e`
   y en `/config` va en 0173, con su propio contrato.

## Contrato de tests

`crates/harpe-tui/tests/providers_detect.rs` con servidores HTTP locales
(`TcpListener`), sin red externa:

- `/api/tags` con dos modelos → `ollama`, reachable, nombres ordenados.
- `/v1/models` con dos modelos → runtime según puerto/forma
  (`lmstudio` en 1234, `llamacpp` en 8080).
- 200 con JSON desconocido → `desconocido`, reachable.
- 500, JSON roto, conexión cerrada y timeout → `reachable: false` con `error`,
  sin pánico y sin bloquear más de ~2 s por endpoint.
- Endpoint LAN en `providers.json` → **no** se intenta conectar (servidor de
  prueba que falla si recibe una conexión).
- `--json` valida schema; texto valida la línea.
- No escribe: el directorio queda con los mismos archivos y `git status`
  limpio.

## Límites

- Sólo lista modelos; no descarga, no ejecuta prompts, no configura nada.
- Sin TLS ni endpoints remotos.
- El sondeo es secuencial: con los tres defaults caídos el comando tarda ~3 s
  (1 s por endpoint). Un endpoint que gotea corta en 1 s; el total depende de
  cuántos endpoints se prueben.
- La UI y la escritura de `providers.json` quedan para 0173.
