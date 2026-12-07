# 0129 — Release v0.2.0

Fecha: 2026-12-03
Estado: preparado; sin tag ni publicación. **Superada por `0165`**: la release
publicable es **0.6.0**, que incluye las fases 0.3–0.6.

## Contexto

`v0.1.0` quedó etiquetada en `126fa8c` con la suite en 110 targets. Después de
ese tag entraron treinta y cuatro piezas verificadas: notificaciones OSC 9, el
arreglo del id muerto, el fan-out de 2–3 agentes, la skill de Harpe, el diff del
panel, la comparación del fan, las anotaciones con handoff, la cola/steer por
panel, la difusión al fan, los mensajes multilínea, la bandeja de entrada, las
capacidades por panel, la confianza de entrada, el filtro de salida, la búsqueda
entre paneles, los números de línea reales, el zoom de panel, la copia de
`path:línea`, el filtro de anotaciones, la edición de mensajes en cola, el paquete
de relevo, la paleta de acciones, la búsqueda en la salida, la bandeja con edad,
los ratios de layout, redimensionar con mouse, el endurecimiento del guard, la compatibilidad de versiones, el flujo ODD, el proveedor local declarado, el ciclo RDD, su vista por panel, el routing proporcional y el paquete Windows preparado.
La suite pasó a 145 targets y el árbol quedó limpio.

El dueño pidió preparar la versión siguiente sin publicar: no hay remote, `gh`
está sin sesión y no se quieren mover tags. Faltaba decidir el número, dejar el
CHANGELOG al día y comprobar que la maquinaria de release acepta la versión.

## Decisión

Se prepara **`0.2.0`**, no `0.3.0` ni `1.0.0`:

- Es un salto *minor*: sólo agrega funcionalidad y correcciones, sin cambios
  incompatibles de configuración, protocolo ni esquema.
- Sigue siendo MVP fase 1 y no promete estabilidad de `1.0.0`.
- No se crea el tag `v0.2.0` ni se hace push: el tag queda para cuando el dueño
  agregue remote y decida publicar.

Cambios de esta pieza:

1. `Cargo.toml` del workspace declara `0.2.0`; `Cargo.lock` queda actualizado y
   `harpe --version` responde `harpe 0.2.0`.
2. `CHANGELOG.md` gana `## [0.2.0] — 2026-12-03` con las treinta y cuatro piezas agrupadas
   por áreas (Añadido, Cambiado, Corregido, Calidad, Notas), sin `[Unreleased]`
   porque `package.ps1` exige que el primer encabezado sea la versión.
3. `README.md` y `docs/guia-inicio.md` mencionan `0.2.0` y aclaran que está
   preparada pero no publicada, y que no hay binarios.
4. No se toca código de producto, tests, daemon, protocolo ni workflow.

## Alcance explícito

- No se crea tag, no se empuja y no se publica nada; el workflow de release sigue
  inerte hasta un `push` de `v*`.
- No hay binarios, instalador, firma ni notarización nuevos.
- No se simula la verificación manual en macOS o Linux: siguen sólo con CI.
- No entra el modo remoto: sigue esperando transporte, autenticación y una
  segunda máquina.
- Sin dependencias nuevas ni cambios de comportamiento.

## Tests / criterios de aceptación

- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D
  warnings` y `cargo build --release` en verde.
- `target/verify-all.ps1` → `OK targets: 145`, `Failed targets: 0`.
- `scripts/package.ps1 -CheckOnly` → `CheckOnly OK: harpe 0.2.0`.
- `harpe --version` → `harpe 0.2.0`.
- El CHANGELOG no afirma nada que el repo no sostenga: 145 targets, Windows
  verificado a mano, macOS/Linux sólo CI y `0.2.0` sin publicar.

## Verificación (Windows, 2026-12-03)

- `Cargo.toml` y `Cargo.lock` en `0.2.0`; `target/release/harpe.exe --version`
  imprime `harpe 0.2.0`.
- `powershell -File scripts/package.ps1 -CheckOnly` → `CheckOnly OK: harpe
  0.2.0`; el script compara `Cargo.toml`, el binario y el primer encabezado del
  CHANGELOG.
- `target/verify-all.ps1` → 145/145; `fmt`, `clippy` y build release limpios.
- No se creó ningún tag: `git tag` sigue mostrando sólo `v0.1.0` en `126fa8c`.

## Consecuencias

- El árbol queda listo para etiquetar `v0.2.0` cuando exista remote y el dueño
  decida publicar; el workflow empaquetará y dejará un borrador, sin publicar
  solo.
- `0.1.0` sigue siendo el último release público y el único tag; el README y la
  guía no confunden «preparada» con «publicada».
- Cualquier release posterior repite el procedimiento: subir versión, CHANGELOG,
  `-CheckOnly`, `verify-all`, tag anotado y push cuando el dueño lo autorice.
- La verificación manual de macOS y Linux y el modo remoto siguen pendientes y
  no los cubre esta pieza.
