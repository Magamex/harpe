# 0118 — Release v0.1.0

Fecha: 2026-12-02
Estado: preparado; el tag lo crea el Orquestador

## Contexto

El flujo propio, el mux, el daemon y las piezas de delegación quedaron
verificados y con la suite en verde, pero el repo nunca tuvo una versión ni un
CHANGELOG. Para que el primer hito sea rastreable y repetible hacía falta un tag
con un resumen legible, sin cambiar el estatus del producto.

## Decisión

Se publica `v0.1.0`, no `1.0.0`: el README declara MVP fase 1 y «no apto para uso
en producción», y la verificación manual sólo cubre Windows con OpenCode. Un
`1.0.0` prometería estabilidad e instalación que todavía no existen.

El tag es anotado, `v0.1.0`, y lo crea el Orquestador; esta pieza no lo crea ni
hace push. Incluye:

- El código y los tests del repo (110 targets).
- El README con la guía de inicio enlazada.
- `docs/guia-inicio.md` y las decisiones `0088`–`0118`, entre otras.
- `CHANGELOG.md` nuevo, agrupado por áreas (Keep a Changelog, español).

No incluye:

- Binarios publicados ni instalador; `0.1.0` se compila desde el código.
- Verificación manual en macOS o Linux: esas plataformas pasan formato, clippy,
  tests y build en CI, pero la pasada manual queda pendiente.
- Una promesa de compatibilidad hacia atrás más allá de la intención de no romper
  el flujo actual antes de `1.0`.

## Alcance explícito

- No se modifica código, tests ni comportamiento.
- No se agrega instalador, empaquetado ni publicación automática.
- No se cambia el esquema de ningún archivo ni el protocolo.
- El tag no se empuja desde esta pieza.

## Tests / criterios de aceptación

- `v0.1.0` apunta al árbol documentado (código, README, guía y CHANGELOG).
- El CHANGELOG no afirma nada que el repo no sostenga: versión `0.1.0`, suite de
  110 targets, soaks de 20 y 60 minutos en verde y CI en tres plataformas.
- La decisión deja explícito qué falta para `1.0.0` y qué no trae el release.

## Verificación (Windows, 2026-12-02)

- `CHANGELOG.md` y `docs/guia-inicio.md` existen y el README los enlaza.
- `Cargo.toml` declara `0.1.0`; los soaks y la suite constan en `0101`, `0105` y
  las decisiones de calidad.
- El procedimiento queda escrito: `git tag -a v0.1.0 -m 'Harpe v0.1.0'`, sin
  `push`, a cargo del Orquestador.

## Consecuencias

- Existe un primer hito rastreable con un resumen por áreas en vez de cien
  slices.
- El proyecto sigue en pre-1.0: la etiqueta no cambia el estatus de producción
  ni la cobertura manual.
- Cualquier release posterior repite el procedimiento: CHANGELOG, tag anotado y
  verificación de enlaces.
