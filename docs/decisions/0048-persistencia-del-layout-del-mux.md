# 0048 — Persistencia del layout del mux

Fecha: 2026-11-29
Estado: implementado; verificado y commiteado en `96bd658`

## Contexto

`0013` dejó la gestión de tabs en el cliente y dijo explícitamente que los tabs
creados en vivo no se persistían entre ejecuciones. El documento base pide en
la sección 16 que el multiplexor pueda recuperar su Layout. Este slice cubre
sólo esa mitad client-side: workspaces, tabs, foco y modo de layout. No toca
el daemon, el protocolo, el cwd ni el comando de las sesiones.

## Decisión

1. **Archivo declarado.** `mux-layout.json` bajo `--profile-dir` (`.harpe` por
   defecto), con esquema `harpe-mux-layout/v1` y campos cerrados. Un esquema
   distinto o un campo extra se rechaza: el mux siempre puede arrancar desde
   las sesiones vivas en vez de adivinar un formato desconocido.
2. **Sólo geometría y referencias.** El archivo guarda nombres de workspace y
   tab, ids de sesión, foco y modo de layout. Nunca guarda tokens delegados,
   notas, rutas, hashes, contenido de pantalla ni prompts.
3. **Guardado explícito.** Con el prefijo armado, `s`/`S` abre un modal `y/N`
   titulado `guardar layout`. Sólo `y` escribe: primero pasa por el guardarraíl
   de rutas del repo, deja un backup si ya existía el archivo y reemplaza el
   destino de forma atómica. `n` o cualquier otra tecla no escribe nada. No hay
   escritura automática al crear, cerrar o abandonar tabs.
4. **Restauración explícita y tolerante.** `harpe mux --restore-layout` lee el
   archivo antes de entrar en pantalla completa; no se combina con `--tab` ni
   con ids de sesión. Los ids que el daemon ya no conoce o que son delegados
   sin token se descartan; se omiten tabs y workspaces que quedan vacíos y el
   foco se acota al número de paneles supervivientes. Si no hay archivo, el
   comportamiento sigue siendo el de antes: adjuntar todas las sesiones vivas.
   Restaurar no crea sesiones ni las mata.
5. **Sin pieza de perfil.** La persistencia es un control del mux, como la
   creación de tabs: ni `--plain` ni un panel `off` cambian esta conducta, y
   no cuenta bytes en `harpe profile cost`. No hay daemon, protocolo, hooks,
   configuración global ni llamada a modelo.

## Interfaz

```text
Ctrl+B, s                       # abre el modal; no escribe todavía
┌ guardar layout ─────────────────────────────────────────────┐
│Guardar mux-layout.json en el repo? y/N                     │
│ids, foco y layout · sin tokens ni contenido               │
└──────────────────────────────────────────────────────────────┘
y                               # escribe con backup y reemplazo atómico
n / otra tecla                  # descarta sin tocar archivos

harpe mux --restore-layout      # lee .harpe/mux-layout.json; sólo lectura
```

Mientras el modal está abierto, el mouse y el pegado no llegan al PTY, igual
que ocurre con el modal de prompt de `0041`.

## Alcance explícito

- No persiste worktrees, comandos, cwd, tamaño de PTY ni scrollback: ésos
  quedan en el daemon o fuera de este slice.
- No migra formatos antiguos: un archivo ajeno se rechaza con error acotado.
- No expone el contenido del archivo en el título del mux ni en `harpe agents`.
- No cambia `session.list`, `session.stats` ni ningún método del protocolo.

## Tests

- `crates/harpe-tui/tests/layout_store.rs`: 7 contratos puros (ida y vuelta de
  workspaces/tabs/foco/layout, índices acotados, poda de sesiones muertas,
  rechazo de esquema y campos extra, escritura atómica con backup, ausencia de
  tokens/notas/contenido en el JSON y mapeo de `Prefijo+s` sin afectar `t`).
- `crates/harpe-tui/src/layout_store.rs`: esquema, lectura, captura,
  restauración tolerante, poda de ids vivos y escritura atómica.
- `crates/harpe-tui/src/workspaces.rs`: `prune_empty` mantiene el árbol con un
  tab visible como mínimo.
- Regresión: `tabs.rs`, `tab_management.rs`, `mux.rs`, `plain_mode.rs`,
  `mux_prompt_preview.rs` y el resto de la suite del workspace.

## Verificación (Windows, 2026-11-29)

- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
  -D warnings`, `cargo test --workspace` y `cargo build --release`: en verde.
  Hubo un `LNK1104` transitorio del linker al relinear el test de este slice;
  se reintentó y pasó sin cambios de código.
- `scripts/mux-layout-check.ps1`: 8 checks en verde; comprueba los contratos,
  que `--restore-layout` aparece en la ayuda, que rechaza ids explícitos antes
  de conectar y que esa negativa no escribe archivos ni cambia el HEAD.
- Sin push, sin configuración global y sin artefactos fuera de `target/` y del
  directorio temporal de los tests. Los checks automáticos no llaman a ningún
  modelo; la comprobación interactiva sí usó un turno real de OpenCode.
- Comprobación interactiva con dos sesiones reales de OpenCode sobre una pipe
  privada y una terminal PTY, sin tocar el daemon por defecto:
  - `Ctrl+B,c` creó un segundo tab desde el picker; `Ctrl+B,Espacio` cambió su
    layout a `even-vertical`. `Ctrl+B,s` abrió el modal; `n` no creó el archivo
    y `y` lo escribió con los dos tabs, el foco y ambos layouts.
  - Una segunda escritura dejó `mux-layout.json.harpe-backup` con la versión
    anterior (`active: 1`, `even-horizontal`) mientras el archivo vigente tenía
    `active: 0` y el layout cambiado.
  - Al relanzar con `--restore-layout` volvieron los dos tabs, el tab activo y
    su layout; el panel OpenCode restaurado respondió `OK_LAYOUT_RESTORE`.
  - Con `--tab 'alpha/repo:ID1' --tab 'beta/tests:ID2'` se guardaron dos
    workspaces; tras cerrar `ID2` en el daemon, la restauración mostró
    `ws 1/1`, sólo el tab `repo` con `ID1` vivo, el aviso `3 sesiones` en la
    barra superior (recortado por el ancho disponible) y no creó sesiones.
  - El daemon privado se apagó al terminar y no quedaron procesos `harpe`.

## Consecuencias

- La persona puede cerrar el mux y volver al mismo tab, workspace y layout sin
  que el daemon sepa que existen pestañas.
- Escribir sigue siendo una decisión humana: el archivo no se toca al adjuntar,
  cambiar de tab ni desadjuntar.
- La comprobación interactiva se ejecutó en un PTY real con OpenCode y quedó
  registrada arriba; la sonda automática no sustituye a esta revisión.
