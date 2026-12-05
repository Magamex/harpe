# 0160 — Configuración desde la web (0.5a)

Fecha: 2026-12-05
Estado: implementado; verificado con 151/151

## Contexto

Hasta 0.4 la web no escribía archivos: el terminal escribe al PTY sólo con
`--allow-input` y las capas viven en `localStorage`. La fase 0.5 abre la
**primera escritura de configuración desde el navegador**, con la regla del
proyecto: una capacidad nueva se habilita explícitamente y con guard.

0.5a cubre los cinco archivos que ya tienen esquema y validación:
`profile`, `providers`, `review`, `checks` y `commands`. `workflow.json` y
`bots.json` se suman en 0.5b y 0.5c, cuando existan sus validadores.

## Decisión

1. **Flag separado `--allow-write`.** Escribir al PTY (`--allow-input`) y
   escribir configuración son capacidades distintas; no se mezclan. Sin el flag,
   `PUT` responde 403 y la página muestra `sólo lectura: reiniciá con
   --allow-write` con `guardar` deshabilitado.
2. **Allowlist cerrada y ruta del servidor.** `PUT/GET /api/config/<name>` con
   `<name>` en `[profile, providers, review, checks, commands]`; el path se arma
   como `<dir>/<name>.json`, nunca con un componente del request. Nombre
   desconocido → 404. `mux-layout.json`, ratios, `.env` y claves quedan fuera.
3. **Validación antes del disco, por dominio.** Cada crate expone un
   `parse_text` que reutiliza su parseo: `ProfileConfig`, `Providers` (v1/v2),
   `ReviewConfig` (parse + validate), `ChecksConfig` y `Commands`. Además se
   recorren todos los strings del JSON con `contains_secret_anywhere` y se
   rechaza cualquier posible secreto. El archivo inválido **no se escribe**.
4. **Errores sin eco.** Al cliente se le devuelve un detalle genérico por archivo
   (`perfil inválido`, `proveedores inválidos`, `revisión inválida`, `checks
   inválidos`, `comandos inválidos`, `JSON inválido`) o
   `el archivo parece contener un secreto`; el mensaje crudo de serde o del
   dominio va a stderr para depurar, nunca a la respuesta. Topes: detalle ≤120 y
   body ≤64 KB (413 si lo supera; 415 si no es `application/json`).
5. **Escritura atómica con guard y backup.** `require_safe` sobre el proyecto
   (el padre de `.harpe`, no el cwd del proceso), `backup` del archivo previo,
   temporal en el mismo directorio y `rename`. Si algo falla, el original queda
   byte-idéntico. Un archivo inexistente se crea; el primero no tiene backup.
6. **CSRF y auth.** `PUT` exige `Origin` exacto de loopback (ausente o ajeno →
   403), token por cookie o `Bearer`, sin CORS; `SameSite=Strict`. `GET` lee con
   token y sirve `{name, exists, valid, schema, bytes, content}` para el editor.
   `/api/state` sólo publica `{name, exists, valid}`, nunca contenido.
7. **Página `/config`.** Navegación lateral por archivo con estado (`no existe`,
   `válido`, `inválido`), editor JSON monoespaciado, `validar` local (sólo
   sintaxis), `guardar` con la validación del servidor, `crear desde plantilla`,
   aviso de cambios sin guardar y `beforeunload`. Sin autoguardado y sin
   “arreglar solo”: un archivo roto a mano no se reescribe por la UI. Enlace
   desde `/` y `/workspace`; CSP estricta sin estilos inline.
   - **Desvío declarado del diseño:** no se agregó el formulario de `profile`.
     Se dejó el editor JSON para las cinco secciones; un formulario por esquema
     es una segunda implementación y se evaluará cuando el esquema lo justifique.

## Verificación

- `fmt`, `clippy -D warnings` y `build --release` limpios; `config` 10/10,
  `serve` 11/11, `web` 12/12, `workspace` 4/4, `serve_ws` 7/7, `commands` 10/10,
  lib 265/265; `verify-all` **151/151**.
- Integración con server real: `PUT` válido con `--allow-write` + cookie +
  `Origin` → 200 y archivo; segunda escritura deja `.harpe-backup`; inválido →
  400 y hash intacto; sin flag → 403; sin `Origin` → 403; secreto → 400; body
  >64 KB → 413; `--dir` absoluto lanzado desde otro cwd → 200; `GET` autenticado
  devuelve contenido; `/api/state` no lo incluye.
- En el navegador de Orca: `/config` lista los cinco estados, edita `profile`,
  guarda (`guardado (61 bytes)`), actualiza el archivo y conserva el backup; sin
  `--allow-write` muestra el banner y `guardar` deshabilitado; a 390 px la
  navegación se desplaza en horizontal.
- La primera prueba encontró cuatro defectos, corregidos antes de cerrar: la URL
  dejó de ser la primera línea de stdout con el flag, el guard usaba el cwd en
  lugar del proyecto de `--dir`, los errores de validación repetían valores y el
  mensaje de arranque estaba desordenado.

## Límites

- Sólo cinco archivos; `workflow` y `bots` no están en la allowlist todavía.
- El editor es JSON, no formularios por sección (salvo lo dicho).
- En móvil la navegación lateral se convierte en una fila horizontal con scroll,
  no en un `<select>` como decía el diseño; se eligió no duplicar la navegación.
- `providers.json` se valida por formato/clase; no se prueba la red del endpoint.
- El contenido de la configuración se lee por `GET` autenticado, no por
  `/api/state`.
- No hay historial de versiones: una escritura deja un solo backup.
- No entran workflow, bots, `--allow-start`, layout del mux, secretos, conectores
  ni probar endpoints.

La 0.5a deja **40 piezas** y **151 targets**.
