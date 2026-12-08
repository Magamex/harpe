# 0173 - Runtimes detectados en el cockpit (lectura)

Fecha: 2026-12-08
Estado: **decidida**; en implementación para 0.9.0

## Contexto

`harpe providers detect` (0172) ya lista Ollama/LM Studio/llama.cpp en loopback
desde la CLI. Falta verlo donde se trabaja. `K` muestra la declaración de
`providers.json` (sin conectarse) y `e` la usa en el flujo; ninguno dice si el
runtime está realmente vivo ni qué modelos expone.

Esta pieza agrega esa información en `K`, de sólo lectura y sin bloquear la TUI.

## Decisión

1. **Detección en segundo plano.** Al arrancar el mux se lanza un hilo que corre
   `providers_detect::detect(<dir del perfil>)` y guarda el `Report` en una
   caché compartida (`Arc<Mutex<…>>`). La UI nunca espera la red.
   - Si al abrir `K` no hay resultado todavía, se muestra
     `local: detectando…`; cuando termina, el próximo render lo usa.
   - `r` en `K` (que ya refresca capacidades) dispara una nueva detección si el
     resultado tiene más de 30 s; si no, reusa el cacheado.
2. **Líneas en `K`.** Después de la línea de declaración, hasta **3** líneas:
   - `local: ollama 127.0.0.1:11434 · 3 modelos`
   - `local: lmstudio 127.0.0.1:1234 · 1 modelo`
   - `local: sin runtimes` si no hay ninguno alcanzable.
   - Un runtime `desconocido` se muestra igual, con `0 modelos` si no lista.
   - Se recortan al ancho del panel (60/62) con el mismo criterio que
     `declaration_lines` (punto final, sin partir en dos líneas).
3. **Sólo lectura.** No escribe `providers.json`, no elige modelo, no descarga,
   no ejecuta prompts. La web `/config` no cambia en esta pieza.
4. **Sin dependencias nuevas.** Se reutiliza `providers_detect` (TcpStream,
   timeout total 1 s, sólo loopback).

## Contrato de tests

- `providers_detect::capability_lines(&report, width)` (o equivalente):
  - report con 3 runtimes alcanzables → 3 líneas con endpoint y cantidad;
  - `sin runtimes` con report vacío;
  - un runtime sin modelos → `0 modelos`;
  - nombres largos: cada línea ≤ 60 y ≤ 62, termina en `.` si recorta;
  - nunca más de 3 líneas.
- El hilo de detección no bloquea: el primer render de `K` sin resultado
  devuelve `detectando…` (test del estado, sin red).
- `K` con caché poblado muestra las líneas; `r` no rompe si la detección falla.
- Sin escritura: el comando/TUI no toca `providers.json` ni `.harpe`.
- `verify-all` pasa a **158/158** si se agrega un archivo de test; si los tests
  van dentro de unitarios existentes, sigue 157 y se reporta el número real.

## Límites

- Sólo `K` (TUI); `/config` web y escritura quedan para 0174.
- La detección puede tardar hasta ~3 s si los tres defaults están caídos; la UI
  muestra `detectando…` mientras tanto.
- Si `providers.json` es inválido, `detect()` falla, la declaración ya muestra
  el error y la línea local se queda en `detectando…`; corregir el archivo y
  `r` reintenta.
