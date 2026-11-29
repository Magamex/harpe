# 0020 — Flujo propio, slice 6: instrucciones por agente

Fecha: 2026-11-26
Estado: implementado; verificado y commiteado en `8aac57f`

## Contexto

La sección 5.3 del documento base pide «una biblioteca de instrucciones en
markdown que se carga según el contexto; la terminal genera, por cada agente,
el archivo que ese agente lee; hay que verificar la convención de cada uno antes
de implementarlo». La 5.5 pide no pisar los archivos de instrucciones ajenos
(cita Gentle-AI), escribir en bloque delimitado o archivo aparte y detectar el
conflicto.

Los slices 0015–0019 cerraron memoria, inyección, tareas, recibos y estados
derivados. La decisión `0016` dejó constancia de que todavía no había una
convención verificada por agente y de que no se escribía ningún archivo de
instrucciones. Este slice cierra esa parte sin inventar convenciones.

### Convención verificada

La única convención comprobada es **OpenCode V2 (v2.4.1) lee `AGENTS.md` del
proyecto**. La evidencia está en el documento base, línea 768: se puso un
marcador en `AGENTS.md` y el modelo respondió `PROBE-AGENTS-V2-OK`; el evento es
`session.instructions.updated` con clave `core/instructions`. En este repo no
hay evidencia equivalente para Claude Code ni para Codex: figuran como
documentados, no verificados (`AGENTS.md`, decisiones tomadas). Tampoco hay una
convención de skills verificada en ninguno de los dos documentos.

`opencode --help` muestra `--prompt string`, pero no expone ninguna opción de
instrucciones o skills; por eso la generación del archivo es explícita y no un
efecto colateral de arrancar una sesión.

## Decisión

1. **Biblioteca en archivos planos.** Nueva crate `harpe-instructions` con
   `InstructionStore::init/add/list/get`. Cada entrada es un `.md` legible y
   editable a mano: `# <título>`, `- fecha:`, `- motivo:`, `- contextos:` y el
   cuerpo. Sin índice, sin base de datos y sin estado global. Reutiliza el
   filtro de secretos de `harpe-memory` y valida límites antes de escribir
   (título 1–120, cuerpo 1–2000, resumen 2000 caracteres). La escritura es
   atómica (`.tmp` + `rename`), el id es nombre de archivo validado y se tolera
   BOM UTF-8 de PowerShell 5.1, igual que en los slices anteriores.
2. **Carga por contexto, decidida por el motor.** `digest(entries, context,
   max)` selecciona las entradas marcadas `general` más las del contexto
   pedido, las ordena por id y recorta con un marcador explícito
   `...(truncado)`. Es determinista y acotada. El modelo no elige qué se carga.
3. **Un bloque delimitado y con sello.** `render_block` envuelve el resumen con
   `<!-- harpe:instructions:start <sha256-12> -->` y
   `<!-- harpe:instructions:end -->`. El hash cubre sólo el cuerpo generado.
   `apply_block` reemplaza únicamente ese bloque, conserva el texto anterior y
   posterior, y es idempotente. Si alguien editó el cuerpo a mano, el sello no
   coincide y la instalación falla: hace falta `--force` para reemplazarlo.
   Un bloque inconcluso se rechaza en vez de repararse solo.
4. **Conflicto ajeno detectado, nunca reescrito.** `detect_foreign_block`
   reconoce marcadores de inicio de otro tool (p. ej.
   `<!-- gentle-ai:instructions:start -->`) y bloquea la escritura incluso con
   `--force`. Un comentario HTML corriente (`<!-- TODO: revisar -->`) no cuenta
   como bloque ajeno, para no dejar la instalación bloqueada sin salida.
5. **Sólo OpenCode tiene destino por defecto.** `resolve_target("opencode",
   None)` devuelve `AGENTS.md` relativo al directorio de trabajo. Para
   `claude`, `codex` o cualquier otro nombre hace falta `--file <ruta>`; el
   mensaje de error lo dice. Forzar un destino no inventa una convención: es
   una decisión explícita de quien ejecuta el comando.
6. **Nada se escribe por defecto.** `harpe instructions render` imprime el
   bloque; `install` es dry-run y sólo muestra el archivo resultante. Hace falta
   `--apply` para tocar un archivo. No se instalan hooks, no se escribe
   configuración global, no se crean `.opencode/`, `.claude/` ni `.codex/`, y
   ningún comando toca el `AGENTS.md` del repo salvo que la persona lo pida
   explícitamente como destino. El check de extremo a extremo comprueba el hash
   del `AGENTS.md` del repo antes y después.
7. **Skills quedan fuera de este slice.** No hay formato ni ruta de skills
   verificada para OpenCode V2; escribir `.opencode/skills/` sería inventar una
   convención. La biblioteca de instrucciones es la mitad verificable de 5.3;
   las skills y la revisión por niveles y delegación se cubrieron después en
   `0022`, `0025` y `0027`.

## Interfaz

```powershell
harpe instructions init
harpe instructions add --title 'Convenciones de Rust' --why 'Sobrevive entre sesiones' `
    --context rust --body 'Usa cargo fmt antes de cerrar.'
harpe instructions list
harpe instructions show <id>
harpe instructions render --context rust
harpe instructions install --context rust                 # dry run, escribe AGENTS.md sólo en pantalla
harpe instructions install --context rust --apply         # OpenCode: AGENTS.md del cwd
harpe instructions install --agent claude --file CLAUDE.md --context rust --apply
```

Todos los comandos aceptan `--dir <ruta>` (por defecto `.harpe/instructions`).
Mover o borrar ese directorio apaga la pieza: sin entradas el bloque sale vacío.

## Alcance explícito

- No hay daemon, protocolo, hooks ni cambios en el TUI interactivo. Es una CLI
  de archivos, como memoria, tareas y recibos.
- El bloque no se inyecta automáticamente al crear una sesión: la inyección de
  memoria (0016) sigue siendo el único mecanismo automático y no se tocó.
- No se le pide al modelo que siga el bloque; se le entrega un archivo que su
  agente ya lee. No hay benchmark ni medición de tokens.
- No hay skills, plugins ni descubrimiento de instrucciones por agente. La
  convención de Claude Code y Codex sigue sin verificarse.

## Tests

- `crates/harpe-instructions/src/lib.rs`: 2 tests unitarios (hash corto en
  minúsculas y entradas `general` siempre cargadas).
- `crates/harpe-instructions/tests/instructions.rs`: 9 contratos (Markdown
  editable con BOM, secretos y topes rechazados antes de escribir, resumen
  contextual determinista y acotado, bloque con sello, reemplazo idempotente,
  edición a mano protegida, archivos sin marca vs. bloque ajeno, marca
  inconclusa, y único destino por defecto verificado).
- `scripts/instructions-check.ps1`: 33 checks de extremo a extremo con el
  binario release: init, add, edición con BOM desde PowerShell, render por
  contexto, dry run, install, idempotencia, edición a mano, `--force`, bloque
  de Gentle-AI, secreto rechazado, agente sin convención, `--file` explícito y
  comprobación de que no cambiaron el HEAD ni el `AGENTS.md` del repo.
- `cargo test --workspace -j 1`: 197 passed, 0 failed (42 suites).
- `cargo fmt --all -- --check`: limpio.
- `cargo clippy --workspace --all-targets -- -D warnings`: exit 0 (sólo los dos
  warnings preexistentes del manifest).
- `INSTRUCTIONS CHECK OK`. También en verde: `workflow-check.ps1`,
  `receipts-check.ps1`, `tasks-check.ps1`, `memory-check.ps1`,
  `memory-inject-check.ps1` y `smoke.ps1`.

## Verificación (Windows, 2026-11-26)

- `CARGO_TARGET_DIR` aislado en
  `C:\Users\mange\AppData\Local\Temp\opencode\harpe-verify-target-18`. No se
  tocó `target/release` del repo, no se cerraron ventanas ni se reinició el
  daemon del pipe por defecto.
- Verificado y commiteado en `8aac57f`.

## Consecuencias

- La pieza es ignorable: sin entradas no cambia ningún archivo de instrucciones
  y `install` sólo mostraría un bloque vacío.
- Escribir en `AGENTS.md` sigue siendo una acción explícita con `--apply`. El
  bloque protege el texto del usuario, pero la responsabilidad de revisar el
  diff sigue siendo humana.
- Siguiente pieza candidata: skills con convención verificada, y después la
  revisión por niveles y la delegación (5.5). Ninguna tiene evidencia suficiente
  hoy.
