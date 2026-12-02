# 0117 — Guía de inicio

Fecha: 2026-12-02
Estado: documentación publicada; guía en `docs/guia-inicio.md`

## Contexto

El README explica el producto por piezas y las decisiones guardan el detalle
técnico, pero no había un recorrido único para alguien que llega sin contexto:
compilar, arrancar el daemon, abrir la primera sesión, entrar al mux y delegar
sin leer cien documentos. El MVP fase 1 ya tenía todas las piezas; faltaba el
camino de entrada.

## Decisión

Se publica `docs/guia-inicio.md` en español, de unas 183 líneas (dos o tres
pantallas), con ocho pasos numerados y bloques `powershell`:

1. Antes de empezar: Windows, Rust y Git, repo de prueba, agentes disponibles y
   la aclaración de que `0.1.0` no publica binarios.
2. Compilar y arrancar el daemon, con la primera invocación por ruta completa.
3. Primera sesión, `harpe agents` y `harpe server attach`.
4. El mux, sus variantes (`--plain`, `--tab`, `--restore-layout`) y las teclas
   del prefijo, incluidas las de `0110`–`0116`.
5. Delegar, retirar, valorar e inventariar desde el mux, con la CLI equivalente.
6. Opcionales: memoria, tareas, instrucciones, skills y workflow.
7. Guardar la disposición con `s` y recuperarla con `--restore-layout`.
8. Límites, problemas frecuentes y enlaces al README, las decisiones y
   `harpe keys`.

La convención es que la primera compilación y el primer arranque usan
`.\target\release\harpe.exe`; después, `harpe` es ese binario o el del PATH. No
se inventan flags ni funciones: cada comando se contrastó con la CLI real y el
detalle se enlaza al README en vez de repetirlo.

## Alcance explícito

- No reemplaza el README: es un recorrido de entrada, no la referencia.
- No cubre macOS ni Linux como plataformas verificadas a mano; Windows y OpenCode
  son el camino comprobado.
- Claude y Codex quedan mencionados como documentados, no como verificados de
  extremo a extremo.
- No agrega una prueba automática ni un script de onboarding.
- No promete instalador, binarios publicados ni estabilidad de producción.

## Tests / criterios de aceptación

- De cero, con los pasos 1–3 se llega a una sesión OpenCode y al mux.
- El paso 5 permite delegar, retirar, valorar e inventariar sin salir del mux.
- Todos los comandos del esquema aparecen tal cual o bajo la convención `harpe`.
- No hay features ni promesas que el repo no sostenga.
- El enlace `[Guía de inicio](docs/guia-inicio.md)` existe en el README.
- La guía no contradice el README.

## Verificación (Windows, 2026-12-02)

- Revisión contra la CLI release real: `server`, `memory`, `tasks`,
  `instructions`, `skills`, `workflow`, `delegate`, `keys` y sus ayudas; todos
  los comandos del esquema existen con esas formas.
- Cotejo de datos con el README: pipe por defecto, formato de `--tab`, teclas del
  prefijo, delegación con token, veredicto con nota y límites. No hay prueba
  automática: la verificación es de lectura y contraste.

## Consecuencias

- La primera hora de uso queda cubierta por un recorrido corto.
- El README sigue siendo la referencia y las decisiones el detalle; la guía
  enlaza a ambos.
- Cualquier cambio de teclas o comandos obliga a revisar la guía además del
  README.
