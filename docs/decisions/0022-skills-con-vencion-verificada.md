# 0022 — Flujo propio, slice 8: skills con convención verificada

Fecha: 2026-11-27
Estado: implementado; verificado y commiteado en `2ca30ea`

## Contexto

La sección 5.3 del documento base pide «instrucciones y skills» y advierte que
hay que verificar la convención de cada agente antes de implementarla. El slice
0020 dejó las skills fuera porque no había evidencia. La tabla de la sección 5.6
añade el requisito de diseño: registro por índice, con el cuerpo completo
cargado sólo cuando hace falta, porque los resúmenes compactos distorsionan el
contexto.

## Evidencia previa

- Documentación oficial de OpenCode: `SKILL.md` en
  `.opencode/skills/<skill-id>/`, con `name` y `description` en frontmatter;
  OpenCode anuncia el skill cuando es relevante y el agente carga el cuerpo con
  la herramienta `skill`.
- Versión instalada: OpenCode v2.4.2 (el repo tiene como primera clase V2
  v2.4.1; la convención es la misma).
- Tres pruebas en un directorio aislado bajo `target/`, con servidor
  `--standalone` y sesión `--archived`: un skill con frontmatter sin comillas,
  uno con comillas y acentos, y uno generado por `harpe skills install`. En los
  tres casos el agente llamó a `skill` con el id correcto, recibió el contenido
  y respondió exactamente el marcador. No se tocó configuración global ni el
  repo real.

## Decisión

1. **Sólo la convención verificada.** `resolve_root` devuelve
   `.opencode/skills` para `opencode`. Para cualquier otro agente hay que pasar
   `--dir` explícito; no se inventa `.claude/skills`, `.codex/skills` ni nada
   parecido.
2. **Fuentes planas y editables.** Nueva crate `harpe-skills` con store en
   `.harpe/skills`: un Markdown por skill con fecha, motivo, `description`,
   contextos y cuerpo. Mismo filtro conservador de secretos y mismos topes que
   las instrucciones. Los ids son estrictos porque se convierten en nombres de
   directorio.
3. **Salida mínima y autocontrolada.** `render` y `install` generan un
   `SKILL.md` con **sólo** `name` y `description` en frontmatter, un comentario
   con sello SHA-256 de doce caracteres y el cuerpo. El sello se recalcula desde
   el archivo; una edición a mano o un archivo ajeno se rechazan salvo `--force`.
   `install` es dry run por defecto e imprime un plan JSON con los destinos.
4. **Índice separado del cuerpo.** `harpe skills registry` imprime id, nombre,
   descripción, contextos y `body_chars`, sin los cuerpos. `install` filtra por
   contexto (`general` siempre se incluye). Así el agente decide con un índice
   breve y carga el texto completo sólo si llama a `skill`.
5. **Guardarraíles reutilizados.** Cada destino pasa por
   `harpe_guard::require_safe` antes de escribir; `.ssh`, `.git`, claves y rutas
   fuera del repo se rechazan. `--allow-outside` sólo confirma el límite del
   repo. Antes de reemplazar un `SKILL.md` existente se crea
   `<SKILL.md>.harpe-backup`; la primera copia nunca se sobrescribe.
6. **Sin efectos laterales.** No hay daemon, protocolo, hooks, configuración
   global ni escritura automática en el prompt. No se sincronizan skills
   ajenos, no se borra nada y nadie commitea.

## Interfaz

```powershell
harpe skills init
harpe skills add --title 'Revision: diff' --description 'Reviews a frozen change' `
    --why 'Sobrevive entre sesiones' --context rust --body 'Lee el diff completo.'
harpe skills list
harpe skills show <id>
harpe skills render <id>                  # SKILL.md exacto, sin escribir
harpe skills registry --context rust      # índice breve, sin cuerpos
harpe skills install --context rust       # plan JSON, sin escribir
harpe skills install --context rust --apply
```

El comentario del sello es visible para el agente cuando carga el skill; es el
precio de detectar ediciones a mano sin añadir campos no verificados al
frontmatter.

## Alcance explícito

- OpenCode V2 es el único agente con instalación por defecto. Los demás
  requieren `--dir`, igual que las instrucciones requieren `--file`.
- `registry` es una herramienta de inspección; no se inyecta en las sesiones.
  La decisión de carga la hace OpenCode desde la descripción del skill.
- No se mide el ahorro real de contexto con una batería de tareas: sólo se
  expone `body_chars` para comparar el índice con los cuerpos.
- La revisión por niveles, la delegación y la paridad entre agentes siguen
  pendientes (sección 5.5 del documento base).

## Tests

- `crates/harpe-skills/src/lib.rs`: 2 tests unitarios (escapado de comillas en
  YAML y sello que cubre sólo el texto cargado).
- `crates/harpe-skills/tests/skills.rs`: 7 contratos (id y escalares validados,
  round-trip con BOM de PowerShell, frontmatter verificado, índice sin cuerpos,
  sello y `--force`, selección por contexto y raíz por agente).
- `scripts/skills-check.ps1`: 48 checks de extremo a extremo en un repo bajo
  `target/`: formato, registry, dry run, instalación, idempotencia, backup,
  ediciones a mano, archivo ajeno, denegación de `.ssh`, confirmación para
  rutas externas, secretos rechazados y repo real intacto.
- Prueba real con OpenCode v2.4.2: un skill generado por el binario fue
  descubierto y cargado por la herramienta `skill`; la respuesta fue el marcador.
- `cargo test --workspace -j 1`: 214 passed, 0 failed (48 suites).
- `cargo fmt --all -- --check`: limpio.
- `cargo clippy --workspace --all-targets -- -D warnings`: sin errores.

## Verificación (Windows, 2026-11-27)

- `CARGO_TARGET_DIR` aislado en
  `C:\Users\mange\AppData\Local\Temp\opencode\harpe-verify-target-19`. No se
  tocó `target/release`, no se cerraron ventanas ni se reinició el daemon del
  pipe por defecto. El directorio 18 dejó de aceptar ejecutables recién
  enlazados (`LNK1104`); se cambió a uno nuevo en vez de matar procesos ajenos.
- Durante el desarrollo los contratos detectaron que el sello se comparaba con
  el objeto en memoria y no con el archivo; se corrigió recalculando el hash
  desde el `SKILL.md`. El script de PowerShell necesitó claves ASCII en el
  Markdown de origen porque Windows PowerShell 5.1 lee los `.ps1` como ANSI;
  las descripciones con acentos siguen cubiertas por el test unitario.
- Verificado y commiteado en `2ca30ea`.

## Consecuencias

- Instalar skills en un repo con OpenCode crea `.opencode/skills/<id>/SKILL.md`;
  no crea ni modifica `AGENTS.md`, plugins ni configuración global.
- El índice y el cuerpo están separados: inspeccionar no cuesta el texto completo.
- Siguiente pieza candidata: revisión por niveles y delegación (5.5), que sigue
  postergada por riesgo de sobreingeniería.
