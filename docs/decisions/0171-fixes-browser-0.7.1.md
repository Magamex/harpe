# 0171 - Fixes de browser para 0.7.1

Fecha: 2026-12-07
Estado: **decidida**; en implementación

## Contexto

Quedaron dos deudas reales de la 0.6.x/0.7.0, ambas de `harpe browser`:

1. **Descubrimiento en Linux.** El orden de `find_browser` es `msedge`,
   `chrome`, `chromium`, `google-chrome`. En Ubuntu 24.04 `/usr/bin/chromium`
   es el snap: arranca pero no abre CDP, así que `harpe browser check` falla
   aunque haya Google Chrome real. El CI lo esquiva con `HARPE_BROWSER`, pero un
   usuario no debería necesitarlo.
2. **Limpieza en Unix.** `kill_tree` mata solo el proceso padre (`child.kill()`);
   Chrome deja hijos (zygote/crashpad) que pueden seguir escribiendo en el
   perfil temporal y hacer fallar `remove_dir_all` tras los reintentos. En
   Windows ya se mata el árbol con `taskkill /T`.

## Decisión

1. **Orden de descubrimiento**: `msedge`, `chrome`, `google-chrome`,
   `chromium`. Google Chrome pasa antes que Chromium para no elegir el snap
   roto de Ubuntu; si solo hay Chromium, se sigue usando. `HARPE_BROWSER`
   mantiene prioridad absoluta. Se actualiza la nota de la decisión 0163.
2. **Grupo de procesos en Unix**: el navegador se lanza en su propio grupo
   (`CommandExt::process_group(0)`) y al cerrar se mata el grupo completo con
   `libc::kill(-pid, SIGKILL)`, además de `child.kill()`/`wait()`. Windows sigue
   con `taskkill /F /T`.
   - Se agrega `libc` como dependencia **sólo Unix** en `harpe-tui`
     (`[target.'cfg(unix)'.dependencies]`); ya está en el lock como transitiva.
3. **Sin cambios de comportamiento** en el resto del motor: mismas flags, mismo
   `DevToolsActivePort`, misma evidencia, mismo `--json`.
4. **Versión 0.7.1** después de verificar (tag y release aparte, como 0.7.0).

## Contrato de tests

- Unitario del orden: `google-chrome` antes que `chromium` (constante de
  candidatos o función pura), y `HARPE_BROWSER` sigue ganando.
- En Unix, un test con un `PATH` temporal que contenga `chromium` y
  `google-chrome` elige `google-chrome` (sin tocar el `PATH` global si se puede
  inyectar; si no, test de la constante).
- `cargo test -p harpe-tui --test browser` sigue 5/5 en Windows; CI Linux/macOS
  lo corre con el navegador real.
- El test de limpieza de perfiles (`a_clean_page_is_ok...`) no debe dejar
  `harpe-cdp-*` en `TEMP`.
- `verify-all` sigue en 156/156 (sin targets nuevos salvo unitarios de lib).

## Límites

- No se valida el binario del navegador (probar que abra CDP): solo se corrige
  el orden y la limpieza. Un Chromium roto elegido explícitamente por
  `HARPE_BROWSER` sigue fallando con exit 2, como corresponde.
- Sin cambios para Windows: Edge/Chrome siguen primero.
