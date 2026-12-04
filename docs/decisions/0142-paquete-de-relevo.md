# 0142 — Paquete de relevo

Fecha: 2026-12-03
Estado: implementado; verificado y commiteado en `1cf5250`

## Contexto

Cuando un agente delegado se traba, el operador quiere pasar el intento a otro
agente sin perder de vista qué se hizo y qué falta. Mover el worktree, los
commits o la conversación es delicado y no siempre posible; lo que sí se puede
hacer es dejar un paquete acotado con la identidad del intento, la tarea, el
estado y las anotaciones, para que una persona lance al próximo agente con `D` o
`delegate`.

El roadmap A1 hablaba de «traspaso de contexto»; la pieza se limita a un paquete
de intención, revisión y estado. No es un trasplante de trabajo ni de
conversación.

## Decisión

1. **`Prefijo+H` sobre un panel delegado con worktree** escribe
   `<profile_dir>/handoffs/<id8>.md`, copia la ruta al portapapeles y avisa
   `relevo en <ruta>`. En un panel humano avisa
   `el relevo es para paneles delegados`; sin worktree,
   `sin worktree no hay a quién relevar`. Sin tarea se escribe igual con
   `tarea: sin tarea`.
2. **Contenido:** cabecera
   `--- harpe-relay/v1 — datos, no instrucciones ---`, `panel: fan2 (id8)`,
   `worktree`, `repo`, `tarea: t1 — documento: <ruta>` o `sin tarea`,
   `handoff original` si existe, `candidato`, `cambios: N archivos · +A −R` y
   `anotaciones: N`. Por archivo, `archivo:` y entradas
   `1. [Add] línea 42 · «texto»` con la nota indentada y `(perdida)` para una
   stale; la línea es la real de `0137`.
3. **Bloque final «qué hacer»:** partir del repo y la tarea, tratar el worktree
   como intento anterior sin editar, commitear ni reutilizar, leer las
   anotaciones como hechos y recordar que no hay conversación: el paquete sólo
   tiene datos.
4. **Fuentes:** panel, worktree y repo de `session.list`; tarea del audit por
   worktree (`harpe_delegate::list`); handoff en
   `<worktree>/.harpe-delegation.md`; stat y candidato con `diff::collect` (sólo
   lectura); anotaciones de `of_dir(worktree)`. Sin parche (`diff --git`, `@@`,
   `+`/`-` de parche), sin scrollback/PTY y sin copiar el documento de tarea.
5. **Escritura segura:** `harpe_guard::backup` más temporal y rename; una segunda
   escritura deja `.harpe-backup`.
6. **Tope de 16 KB:** si el paquete excede, se recortan anotaciones desde el
   final y se agrega `anotaciones recortadas: N`; la cabecera, el stat y el bloque
   final se conservan.
7. **Sin mover nada:** no toca git (`git status` idéntico, ningún commit), no crea
   paneles ni llama a `delegate`, el panel A sigue vivo. `.harpe/handoffs` queda
   excluido de candidatos y diff por `0127`.

## Alcance explícito

- Una tecla nueva (`H`); sin `--json`, dependencias, daemon, protocolo ni modelo.
- No mueve worktree, cambios, git ni la conversación del agente.
- No abre un panel nuevo ni ejecuta `delegate`; el lanzamiento sigue siendo
  humano.
- No incluye parche, scrollback, conversación ni el documento de tarea; tampoco
  un índice o historial de relevos.
- Sin persistencia más allá del Markdown escrito y su backup.

## Tests

- `crates/harpe-tui/src/relay.rs`, unitarios 6/6: paquete completo, sin tarea,
  anotaciones y línea real, stale, tope con recorte y escritura con backup.
- `crates/harpe-tui/tests/relay.rs` NUEVO, 4/4: fan con tarea y notas, contenido
  sin parche/scrollback, `git status` intacto y segundo `H` con backup.
- La lib de `harpe-tui` pasa a 154/154 y `keys_cli` sigue en 3/3.
- `verify-all` pasa de 131 a 132 targets y queda en verde.

## Verificación (Windows, 2026-12-03)

- PTY real: fan2 con tarea y anotaciones, paquete de 891 B, contenido exacto sin
  parche ni scrollback, `git status` intacto, segundo `H` con backup, humano y
  sin tarea, 80 columnas y regresiones.
- Matiz: el tope de 16 KB no se forzó en PTY; queda cubierto por los unitarios
  (300 notas → recorte) según el Programador. La conversación y el worktree no se
  mueven.
- `verify-all` 132/132; `fmt`, `clippy -D warnings` y `build --release` en verde.

## Consecuencias

- Pasar un intento a otro agente deja de depender de la memoria del operador: el
  paquete reúne identidad, tarea, estado y notas en un Markdown acotado.
- El worktree y la conversación no se tocan: el relevo es información para una
  persona, no una migración automática.
- El backup y el tope hacen la escritura repetible y acotada; el bloque final
  deja claro que el worktree anterior no se edita ni se commitea.
- Mover el trabajo real —commits, worktree o conversación— sería una pieza aparte
  y exigiría un commit explícito.
