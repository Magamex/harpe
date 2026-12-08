# 0174 - Modelos locales en `/config` (lectura + ayuda de edición)

Fecha: 2026-12-08
Estado: **decidida**; en implementación para 0.10.0

## Contexto

`providers detect` (0172) y `K` (0173) ya muestran los runtimes locales. La web
`/config` ya edita `providers.json` con guard, backup y validación (0.5a), pero
no muestra qué modelos hay corriendo ni ayuda a declararlos. Esta pieza cierra
ese lazo sin inventar un segundo camino de escritura.

## Decisión

1. **Endpoint de sólo lectura**: `GET /api/providers/detect` con el token de la
   sesión (igual que `/api/state`; 401 sin token, 405 en otros métodos).
   - Corre `providers_detect::detect(&app.dir)` (sólo loopback) en
     `spawn_blocking`, con caché de **30 s** en el `App` (mutex + `Instant`) para
     no sondear en cada poll. Un fallo de `providers.json` devuelve 200 con
     `runtimes: []` y `error` acotado.
   - JSON con el schema existente `harpe-providers-detect/v1` (no se inventa
     otro).
2. **Panel en `/config`**: al editar `providers`, un panel "modelos locales
   detectados" (análogo al de bots):
   - `detectando…` mientras carga; luego `sin runtimes locales`, un error, o
     una lista runtime/endpoint/modelos.
   - Cada modelo tiene botones **default**, **worker** y **reviewer** que
     **editan el textarea** de `providers.json` (no hacen PUT): componen un v2
     a partir del JSON actual si parsea (si no, plantilla v2), setean
     `default` o `roles.<rol>` a `{kind, model, endpoint}`, lo pretty-printean y
     marcan el editor como sucio. El usuario guarda con el botón existente
     (guard/backup/validación ya probados).
   - Sin `--allow-write`, los botones quedan deshabilitados con una nota; el
     panel igual lista los runtimes (lectura).
   - Todo el texto dinámico se inserta con `textContent` (sin `innerHTML`).
3. **Sin escritura desde el endpoint**: la detección no toca `providers.json`
   ni `.harpe`; el único write sigue siendo el PUT existente.
4. **Versión 0.10.0** después de verificar.

## Contrato de tests

- `serve`: `GET /api/providers/detect` sin token → 401; con token → 200 y
  schema `harpe-providers-detect/v1`; `POST` → 405.
- Caché: dos llamadas seguidas no vuelven a sondear (función de caché o
  contador de intentos en un test unitario, no por tiempo).
- `GET /config` contiene el panel (`id="detect-panel"`) y `config.js` referencia
  `/api/providers/detect`; sin `--allow-write` el HTML marca `data-allow-write`
  false y el JS deshabilita los botones.
- El botón no hace red de escritura: un test del compositor puro (dado un JSON
  y un modelo, devuelve el v2 con el rol) y otro que un JSON inválido cae a la
  plantilla.
- Sin escritura: `providers.json` y `.harpe` quedan iguales tras abrir el panel.

## Límites

- No descarga modelos ni elige uno por el usuario sin que confirme y guarde.
- Sólo loopback; un endpoint LAN/remoto no se muestra.
- La edición es asistida: el usuario revisa el JSON y guarda.
