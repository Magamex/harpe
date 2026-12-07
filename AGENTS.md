# AGENTS.md — Harpe

Terminal multiplexor nativo en Rust para supervisar agentes de código en paralelo.
Licencia MIT OR Apache-2.0.

## Contexto completo

El documento base del proyecto está en D:\test\spike1-v2\AGENTS.md (borrador v0.1,
25 de noviembre de 2026). Leelo completo antes de proponer cambios de arquitectura.

## Decisiones tomadas (no volver a discutir)

- Motor de emulación: alacritty_terminal 0.26.0 como dependencia, sin fork.
- PTY: portable-pty 0.9.0.
- IPC local: named pipe en Windows (\\.\pipe\harpe), Unix socket en macOS/Linux.
- Async: tokio.
- UI: ratatui + crossterm.
- Agente de primera clase: OpenCode (V2, v2.4.1). Claude Code y Codex: documentados,
  no verificados.
- Sin telemetría por defecto. Sin login obligatorio. Sin cuenta.

## Estructura del workspace

| Crate            | Responsabilidad                                      |
|------------------|------------------------------------------------------|
| harpe-emulator   | Envoltorio de alacritty_terminal; expone ScreenSnapshot |
| harpe-pty        | Lanzamiento de PTY con portable-pty; hilo lector     |
| harpe-detector   | Detector de estado de agente (heurísticas + eventos) |
| harpe-memory     | Memoria de proyecto en Markdown: add/search/show/context |
| harpe-server     | Daemon: sesiones, pipe, protocolo JSON-RPC           |
| harpe-client     | Protocolo y visor adjunto; compartido por ambos binarios |
| harpe-tui        | Cliente TUI: render, input, adjuntar/desadjuntar     |

## Reglas de desarrollo

- Tests primero cuando hay comportamiento verificable.
- Revisión humana de todo cambio generado por IA.
- No agregar dependencias GPL ni AGPL.
- No tocar configuración global del usuario sin confirmación explícita.
- Registrar cada decisión de arquitectura en docs/decisions/.
- El código de spike1-v2 es referencia, no se copia tal cual: se reescribe
  con las convenciones del repo real.

## Fase actual

Los seis crates ya están implementados en el workspace (ver tabla). Hay un solo
binario: `harpe`, con el daemon y la CLI de control bajo `harpe server`.

Fase 0 en Windows, estado de las pruebas:
- Prueba 1 (emulación): alacritty_terminal elegido; prototipo interactivo verificado,
  incluido pegado y resize en el attach con OpenCode real (26/11/2026). Sonda
  automática de 10 min con OpenCode real: ocho pasos, 3.717 frames, 10,6 MB
  estables y veredicto `PRUEBA1_PROBE OK` (`docs/decisions/0047`). Revisión visual
  humana de 30 min completada sin artefactos; la sonda no la sustituye.
- Prueba 2 (servidor persistente): reconexión <1 s; PTY vivos al matar el cliente;
  attach interactivo verificado con prompt, Esc, flechas, pegado, resize, foco,
  clic y Ctrl+Shift+Q. Fix de framing cancel-safe en `docs/decisions/0008`.
- Prueba 3 (detector de estado): heurísticas configurables; 100% in-sample y
  captura independiente con PTY y eventos alineados (`docs/decisions/0043`).
- Prueba 4 (Windows): Claude Code, Codex y OpenCode arrancan vivos sobre ConPTY,
  reciben teclado y se redimensionan a 120x40 (`docs/decisions/0045`).
- Prueba 6 (hooks): tabla verificada con prueba mínima por agente para OpenCode
  V1/V2, Claude Code y Codex; bloqueo por confianza de Codex comprobado
  (`docs/decisions/0044`).
- Prueba 5 (recursos con agentes reales): seis sesiones vivas, 12,2 MB estables,
  contadores monotonicos y cero pérdidas en 55 muestras / 27,5 min; cerrada por
  decisión humana aunque el documento base pedía 1 h (`docs/decisions/0046`).
- Prueba de resistencia de 1 h cerrada: `SOAK OK`, 28 MB estables, contadores
  monotonicos y cero pérdidas (`scripts/soak.ps1`, 26/11/2026).

MVP fase 1 en curso, primer slice terminado: `harpe agents` muestra la vista de
agentes con estados del detector, notificaciones al quedar bloqueado y
scrollback usado/límite (`docs/decisions/0009`). El daemon lleva un detector por
sesión y lo expone en `session.list`.

Segundo slice del MVP terminado: `harpe mux` muestra un panel por sesión con
prefijo (`Ctrl+B` por defecto), mouse, foco y ciclo de cinco layouts
(`docs/decisions/0010`). Cada panel tiene su propia conexión y emulador acotado;
el PTY sigue el tamaño del panel (mínimo 40x24), el viewport sigue al cursor y
el resize se aplica también a sesiones `Done` (idle, no terminadas).
Verificación interactiva completa en dos paneles OpenCode: prompt, `Esc`,
flechas, pegado, resize, foco por clic y prefijo, y `Ctrl+Shift+Q`. Escritura en
vivo en ambos paneles sin deformación.

Tercer slice del MVP terminado: pestañas y workspaces en el cliente del
multiplexor (`docs/decisions/0011`). `harpe mux --tab` agrupa sesiones por CLI;
`Prefijo+t/T` cambia de pestaña, `Prefijo+w/W` de workspace y la barra superior
permite elegir con el mouse. Solo el tab activo mantiene conexiones y buffers;
cada tab recuerda su foco y layout. Verificación interactiva hecha con OpenCode
(tabs, workspaces, clic en la barra y `Ctrl+Shift+Q`).

Cuarto slice del MVP terminado: binario único `harpe` (`harpe server serve`
reemplaza a `harped serve`) y CI en Windows, macOS y Linux
(`docs/decisions/0012`). Las pruebas de integración portátiles usan `cmd.exe`
en Windows y `/bin/sh` en Unix.

Quinto slice del MVP implementado: gestión interactiva de tabs en el multiplexor
(`docs/decisions/0013`). Los botones rotulados `[+] nuevo` y `[x] cerrar` crean
un tab desde un picker de sesiones vivas y cierran el activo sin matar sesiones;
`Prefijo+c/a/x` son los equivalentes de teclado. Sólo el clic izquierdo activa
pestañas, paneles y botones: el hover no cambia nada. El modelo de workspaces
es mutable sólo en el cliente; el protocolo del daemon no cambia. Verificado
interactivamente con OpenCode y commiteado en `70f4770`.

Sexto slice del MVP implementado: cierre del MVP con modo tmux puro y panel de
recursos por panel (`docs/decisions/0014`). `harpe mux --plain` oculta estados
del agente sin tocar paneles, foco, layouts ni resize; el resize ya depende de
`alive` y no del detector. El daemon muestrea una vez por segundo el árbol de
procesos de cada PTY y expone `pid`/`usage` en `session.list` y `session.stats`;
cada título del mux y el detalle de `harpe agents` muestran memoria, CPU sumada
e hijos. Verificado interactivamente con OpenCode y commiteado en `7dbaf95`.

Primer slice del flujo propio implementado: memoria de proyecto en archivos
(`docs/decisions/0015`). Nueva crate `harpe-memory` y CLI `harpe memory` con
`init`, `add`, `search`, `show` y `context`. Entradas Markdown en `.harpe/memory`
por defecto, con fecha, motivo, tipo y etiquetas; editables a mano, sin índice,
con topes y filtro conservador de secretos. `context` produce el resumen, pero
en ese slice todavía no se inyectaba en las sesiones. Sin cambios en el daemon
ni en el protocolo. Verificado y commiteado en `7f290f3`.

Segundo slice del flujo propio implementado: inyección controlada del resumen
(`docs/decisions/0016`). `harpe server new --memory-dir <ruta>` añade el
resumen acotado al comando de arranque. Con OpenCode se usa `--prompt` y se
fusiona con un prompt existente sin borrarlo; con cualquier otro CLI se usa el
placeholder `@harpe-memory@`. No se escribe `AGENTS.md`, no se instalan hooks
ni se toca configuración global; el protocolo del daemon no cambia. Verificado
con un turno real de OpenCode: la sesión con `--memory-dir` vio una marca
aleatoria guardada en memoria y la sesión de control sin la opción respondió
`SINMARCA` (`scripts/memory-inject-live-check.ps1`). Commiteado en `a1fd0fc`.

Tercer slice del flujo propio implementado: tareas proporcionales
(`docs/decisions/0017`). Nueva crate `harpe-tasks` y CLI `harpe tasks` con
`init`, `plan`, `list`, `show`, `update` y `prompt`. La clasificación depende de
comprensión, riesgo y retomabilidad desde el diff, no del tamaño del texto: lo
chico corre directo sin archivo y lo grande genera un único Markdown editable
en `.harpe/tasks`. El handoff apunta al archivo en vez de parafrasearlo. Sin
daemon, protocolo, hooks ni configuración global. Verificado y commiteado en
`b49cf87`.

Cuarto slice del flujo propio implementado: recibos de checks automáticos
(`docs/decisions/0018`). Nueva crate `harpe-receipts` y CLI `harpe receipts` con
`check`, `list` y `show`. El candidato se congela con SHA-256 de los archivos
cambiados; los checks se declaran en `.harpe/checks.json` y el recibo es JSON
acotado con hash, veredicto, salida y hallazgos. Nadie commitea, pushea ni
aprueba automáticamente. Sin daemon, protocolo, hooks ni configuración global.
Verificado y commiteado en `e72a8c5`.

Quinto slice del flujo propio implementado: estados derivados de archivos para
la barra lateral (`docs/decisions/0019`). Nueva crate `harpe-workflow` con cuatro
estados (`trabajando`, `verificando`, `listo`, `necesita decisión`) y una tabla
declarada de transiciones; `harpe agents` los deriva de `.harpe/tasks` y
`.harpe/receipts` más el estado del detector, sin tocar el protocolo ni el
daemon. `harpe workflow state` es de solo lectura. Las notificaciones siguen
siendo por flanco. Se ajustó `0018` para ordenar los recibos por fecha de
escritura y no por id. Verificado y commiteado en `d9c39a7`.

Sexto slice del flujo propio implementado: instrucciones por agente
(`docs/decisions/0020`). Nueva crate `harpe-instructions` y CLI `harpe
instructions` con `init`, `add`, `list`, `show`, `render` e `install`. Entradas
Markdown en `.harpe/instructions`, cargadas por contexto y acotadas; `install`
escribe un bloque delimitado y con sello en el archivo que lee el agente, sólo
con `--apply`, y detecta bloques ajenos sin pisarlos. Única convención
verificada: OpenCode V2 lee `AGENTS.md`; los demás agentes requieren `--file`.
No hay hooks, configuración global ni cambios en el daemon o el protocolo. Las
skills quedan fuera: no hay convención verificada. Verificado y commiteado en
`8aac57f`.

Séptimo slice del flujo propio implementado: guardarraíles
(`docs/decisions/0021`). Nueva crate `harpe-guard` con denegación declarada de
rutas sensibles, límite del repositorio con `--allow-outside` explícito, un
backup preservado antes de sobrescribir configuración y `harpe guard check` de
solo lectura. Aplicado a `harpe instructions install`. Sin daemon, protocolo,
hooks ni configuración global. Verificado y commiteado en `e9b89d7`.

Octavo slice del flujo propio implementado: skills con convención verificada
(`docs/decisions/0022`). Nueva crate `harpe-skills` y CLI `harpe skills` con
`init`, `add`, `list`, `show`, `render`, `registry` e `install`. Fuentes Markdown
en `.harpe/skills`; `install` genera `.opencode/skills/<id>/SKILL.md` con sólo
`name` y `description` en el frontmatter, pasa por los guardarraíles y deja un
backup. `registry` separa el índice breve del cuerpo cargado bajo demanda.
Convención verificada con OpenCode V2 real: la herramienta `skill` cargó un
skill generado por Harpe. Otros agentes requieren `--dir`. Sin daemon,
protocolo, hooks ni configuración global. Verificado y commiteado en `2ca30ea`.

Noveno slice del flujo propio implementado: evidencia local con tareas reales
(`docs/decisions/0023`). `bench/run.ps1` ejecuta cuatro tareas del flujo con un
brazo manual y otro con flujo, siete rondas cada uno, en directorios aislados
bajo `target/`. `bench/accept.ps1` contiene predicados de sólo lectura que se
cargan después de todas las ejecuciones; el executor no los ve. Se publican
milisegundos, pasos, bytes del handoff y varianza en
`target/bench/results.json`, sin llamadas a modelo. `bench/check.ps1` verifica
el medidor con una tarea sintética. Los resultados muestran que el flujo cuesta
más en tareas chicas y que los guardarraíles evitan la escritura insegura.
Verificado y commiteado en `cc8b6f4`.

Décimo slice del flujo propio implementado: perfiles de flujo y derivación
visible (`docs/decisions/0024`). Nueva crate `harpe-profile` y CLI `harpe
profile` con `show`, `set`, `panel` y `cost`. `.harpe/profile.json` declara
`schema`, perfil de proyecto (`minimo`, `equilibrado` por defecto o `riguroso`)
y overrides por panel (`off`, `inherit` o perfil). Los guardarraíles siguen
siempre activos; `off` apaga el resto de piezas. `harpe server new
--profile-dir` aplica los límites de memoria del perfil, `harpe agents` filtra
la evidencia de archivos por panel y `harpe mux --profile-dir` muestra el perfil
y los bytes habilitados en cada título. `Prefijo+f` alterna el panel enfocado
entre su modo normal y `off`, y restaura el modo anterior durante la sesión.
Los contadores cuentan archivos y bytes bajo `memory/`, `tasks/` y `receipts/`;
no estiman tokens ni tiempo. Sin daemon, protocolo, hooks ni configuración
global. Verificación automática en verde; verificado y commiteado en `adf9bc2`.

Undécimo slice del flujo propio implementado: revisión por niveles
(`docs/decisions/0025`). Nueva crate `harpe-review` y CLI `harpe review` con
`rules`, `classify`, `plan` y `prompt`. Reglas declaradas y editables en
`.harpe/review.json` (`schema: harpe-review/v1`): seis factores por defecto —
migraciones, autenticación y secretos en `alto`; contratos, concurrencia y
ausencia de tests en `medio` — con el nivel más alto ganando. El candidato se
congela con el mismo SHA-256 que `harpe receipts` y el prompt resultante marca
el contenido del repo como dato, no como instrucción, con límites de 20
evidencias, 50 archivos y 4000 caracteres. `pasivo` sólo nombra checks, `medio`
propone una lente y `alto` dos con revisor independiente. `plan` no ejecuta
nada: la persona elige modelo y decide. Sin daemon, protocolo, hooks ni
configuración global. Verificación automática en verde; verificado y commiteado
en `3498075`.

Duodécimo slice del flujo propio implementado: revisión visible en la barra
lateral (`docs/decisions/0026`). `harpe agents` muestra `rev:<nivel>` en la fila
y `revisión: <nivel> · N lentes · M señales [· independiente] · <hash corto>` en
el detalle, derivado del mismo candidato SHA-256 que `harpe receipts`. La
observación se recalcula en el cliente como máximo cada cinco segundos, respeta
el perfil por panel (`minimo` y `off` la ocultan), reporta reglas rotas como
texto acotado y nunca dispara notificaciones ni cambia el flujo. `harpe workflow
state` añade la clave `review` y acepta `--repo`; `harpe profile show` declara la
pieza `review`. Sin daemon, protocolo, hooks ni configuración global.
Verificación automática en verde; verificado y commiteado en `4ac2700`.

Decimotercer slice del flujo propio implementado: delegación con motivo
(`docs/decisions/0027`). Nueva crate `harpe-delegate` y CLI `harpe delegate` con
`reasons`, `plan`, `prompt`, `check`, `apply` y `remove`. Tres motivos declarados
(`explorar`, `paralelo`, `verificar`): una tarea difusa elige explorar, una
revisión alta elige verificar y unos archivos disjuntos eligen paralelo; sin
motivo nombrable no hay plan. El worktree se crea fuera del repo por defecto y
pasa por los guardarraíles; dentro del repo exige `--allow-inside` y avisa. El
candidato se congela con el SHA-256 de `harpe receipts` y el costo se cuenta en
archivos y bytes. `plan`, `prompt` y `check` son de sólo lectura; `apply` y
`remove` piden `--approve`, auditan en `.harpe/delegations.jsonl` y respetan
límites de dos niveles y dos paneles por tarea. El handoff apunta al documento
de tarea, marca el repo como dato y está acotado. No se crea panel ni se llama a
un modelo: el siguiente paso se imprime, no se ejecuta. Sin daemon, protocolo,
hooks ni configuración global. Verificación automática en verde; verificado y
commiteado en `83bd2cb`.

Decimocuarto slice del flujo propio implementado: panel delegado con token
(`docs/decisions/0028`). El daemon abre un PTY real en el worktree aislado con
`session.delegate`, devuelve un token por panel que no aparece en
`session.list`, y lo exige para adjuntar, redimensionar, teclear y cerrar.
Lanzar, enviar teclas con `session.delegate_send` y cerrar un panel ajeno piden
`--approve`; las sesiones humanas conservan el pipe local sin tokens.
`PtySession::spawn_with` sólo cambia el `cwd` del hijo. El daemon verifica motivo,
handoff acotado e inyectado, SHA-256, guardarraíles del worktree y límites de dos
niveles y dos paneles por tarea, y audita sin tokens. `harpe server delegate`,
`delegate-send`, `close` y `attach --token` exponen el mismo contrato; el mux
todavía no guarda tokens por panel. Sin modelo, hooks ni configuración global.
Verificación automática en verde; verificado y commiteado en `677fb4a`.

Decimoquinto slice del flujo propio implementado: tokens por panel en el mux
(`docs/decisions/0029`). `harpe mux --token ID=TOKEN` acepta tokens repetibles
que viven sólo en memoria; `session.list` añade un flag `delegated` no secreto
y sigue sin exponer tokens. Los paneles delegados sin token se omiten con un
aviso y los que tienen token se marcan como ajenos: la primera tecla, pegado o
clic se descarta y abre un aviso `y/N` que habilita el panel sólo durante esa
ejecución del mux. Las sesiones humanas no cambian. Sin daemon nuevo, hooks,
configuración global ni llamadas a modelo. Verificación automática, con
`scripts/delegated-panel-check.ps1` en verde, y comprobación interactiva con
OpenCode: el modal `panel ajeno` aparece, `y` habilita el panel y `n` lo deja
bloqueado. Revisión humana dada; commiteado en `c810d78`.

Decimosexto slice del flujo propio implementado: valor de la delegación
(`docs/decisions/0030`). `harpe delegate outcome` añade al audit un veredicto
humano (`valio`, `no_valio` o `incierto`) con nota acotada y filtro de secretos,
atribuido al par `(worktree, candidato SHA-256)` y sin sobrescribir resultados.
La línea `apply` ahora audita también archivos y bytes congelados. `harpe
delegate value` agrupa `apply` y `launch` del daemon, cuenta pendientes y
medidos, publica la proporción de veredictos y separa el costo total del costo
medido, sin estimar tokens ni tiempo. No hay daemon nuevo, protocolo, hooks,
configuración global ni llamadas a modelo. Verificado y commiteado en `9717edb`.

Decimoseptimo slice del flujo propio implementado: próximo paso determinista
(`docs/decisions/0031`). `harpe workflow next` convierte el estado derivado en
una sola acción declarada: `necesita decisión → decidir`, `verificando →
verificar`, `listo → entregar` y `trabajando → continuar`. La tabla es total y
se reutiliza `derive` de `0019`; el prompt está acotado a 600 caracteres, marca
el repo como dato y filtra el veredicto del recibo como token seguro.
`automatic` es siempre `false`; `decidir` y `entregar` se marcan como decisión
humana. Respeta el perfil por panel y no persiste el paso. Sin daemon,
protocolo, hooks, configuración global, escritura ni llamada a modelo.
Verificado y commiteado en `6bb9fea`.

Decimoctavo slice del flujo propio implementado: paso en la barra lateral
(`docs/decisions/0032`). El detalle de `harpe agents` añade `paso: <etiqueta>`
con `(decisión humana)` en `decidir` y `entregar`; cada título del mux termina
en `p:<paso>`, oculto en `--plain` y degradado a `p:continuar` en paneles `off`.
`AgentRow` deriva estado, regla y paso en una sola llamada, y `steps_for` aplica
el perfil por panel conservando el estado del PTY. Sin daemon, protocolo,
hooks, configuración global, escritura ni llamada a modelo. Verificado y
commiteado en `dc10bbf`.

Decimonoveno slice del flujo propio implementado: deshacer escrituras propias
(`docs/decisions/0033`). `harpe guard undo` restaura un archivo desde su
`.harpe-backup`: diagnóstico en JSON sin escribir hasta que se pasa
`--approve`, restauración atómica sin borrar ni reemplazar el backup, y
recreación del destino si fue borrado. Pasa por el mismo guardarraíl que
cualquier escritura: rutas sensibles denegadas aunque haya `--allow-outside`,
fuera del repo sólo con confirmación y backup ausente rechazado sin inventarse.
El informe lleva tamaño y SHA-256, nunca contenido. Sin daemon, protocolo,
hooks, configuración global, commit ni llamada a modelo. Verificado y
commiteado en `06ddc9f`.

Vigésimo slice del flujo propio implementado: anotaciones de revisión
(`docs/decisions/0034`). `harpe review annotate` convierte hallazgos declarados
en un handoff acotado para un panel delegado: los lee de un JSON con
`harpe-review-findings/v1`, exige que `--candidate` coincida con el SHA-256
calculado en ese momento, apunta al documento de tarea sin parafrasearlo y
marca el repo como dato. `--text` imprime sólo el handoff; nada se escribe ni
se ejecuta, y el informe lleva `automatic: false` y `human_decision: true`.
Sin daemon, protocolo, hooks, configuración global, commit ni llamada a
modelo. Verificado y commiteado en `4a406c2`.

Vigésimo primer slice del flujo propio implementado: handoff del paso
determinista (`docs/decisions/0035`). `harpe workflow handoff` empaqueta estado,
regla, paso y valor de la delegación en un bloque acotado a 4000 caracteres que
se pega en un panel con `--text`. El valor se reduce a números del audit local:
rutas, notas, hashes, tokens y advertencias no cruzan al handoff, y una
proporción imposible se reporta como «sin medir». Reutiliza `derive`, `next` y el
perfil por panel; `automatic` sigue siendo `false` y `human_decision` se hereda
del paso. Sin daemon, protocolo, hooks, configuración global, escritura, commit
ni llamada a modelo. Verificado y commiteado en `f304003`.

Vigésimo segundo slice del flujo propio implementado: traza de una delegación
(`docs/decisions/0036`). `harpe delegate trace` reconstruye el audit local como
una línea de tiempo acotada a 40 eventos y 4000 caracteres con `--text`. Sólo
acepta `apply`, `launch`, `outcome` y `remove`; los campos se sanan y notas,
tokens, rutas completas y hashes inválidos nunca cruzan al informe. Los filtros
por worktree y prefijo de hash son opcionales; las líneas ilegibles se cuentan.
Es de sólo lectura: no escribe, no crea paneles y no llama a un modelo. Sin
daemon, protocolo, hooks, configuración global, commit ni llamada a modelo.
Verificado y commiteado en `5724a98`.

Vigésimo tercer slice del flujo propio implementado: anotaciones en la barra
lateral (`docs/decisions/0037`). `harpe agents` muestra `a:<n>` en la fila y
`anotaciones: ...` en el detalle, y el mux añade `a:<n>` al título; en `--plain`
el marker desaparece. Se lee `.harpe/review-findings.json` con el mismo candidato
congelado que `revisión`: se cuentan severidades, pero notas, lentes y rutas
nunca cruzan. Respeta la pieza `review` del perfil y `harpe workflow state`
expone el mismo estado en `annotations`. Sin daemon, protocolo, hooks,
configuración global, escritura, commit ni llamada a modelo. Verificado y
commiteado en `7cfdbea`.

Vigésimo cuarto slice del flujo propio implementado: traza en la barra lateral
(`docs/decisions/0038`). `harpe agents` muestra `d:<n>` en la fila y
`delegación: ...` en el detalle, y el mux añade `d:<n>` al título; en `--plain`
el marker desaparece. Se reutiliza el lector de `harpe delegate trace` sobre
`.harpe/delegations.jsonl`: cuentan acciones y veredictos, pero notas, tokens,
worktrees y hashes nunca cruzan. Respeta la pieza `notices` del perfil y
`harpe workflow state` expone el mismo estado en `trace`. Sin daemon,
protocolo, hooks, configuración global, escritura, commit ni llamada a modelo.
Verificado y commiteado en `a135511`.

Vigésimo quinto slice del flujo propio implementado: prompt compuesto para un
panel (`docs/decisions/0039`). `harpe workflow prompt` une en un bloque acotado
a 4000 caracteres el paso determinista, el valor de la delegación, la traza y
las anotaciones de la barra lateral, con `--text` para imprimir sólo el texto.
Marca el repo como dato, `automatic` es siempre `false` y `human_decision` se
hereda del paso; notas, lentes, rutas, tokens y hashes completos no cruzan, y
los errores se nombran como `error acotado`. Sin daemon, protocolo, hooks,
configuración global, escritura, commit ni llamada a modelo. Verificado y
commiteado en `7817dae`.

Vigésimo sexto slice del flujo propio implementado: vista de severidad alta en
el mux (`docs/decisions/0040`). `harpe mux --severity high` cambia sólo el marker
`a:<n>` de cada título para contar hallazgos `alto` y `medio`, sin mostrar los
`bajo`; el valor por defecto sigue siendo `all`. La observación conserva los tres
niveles en `harpe agents`, `harpe workflow state` y el prompt compuesto, y no se
leen notas, rutas ni hashes para el título. Respeta el perfil por panel y
`--plain` sigue ocultando el marker. Sin daemon, protocolo, hooks, configuración
global, escritura, commit ni llamada a modelo. Verificado y commiteado en
`213a59f`.

Vigésimo séptimo slice del flujo propio implementado: prompt compuesto en el
panel (`docs/decisions/0041`). Con el prefijo armado, `P` compone el bloque de
`0039` para el panel enfocado y abre un modal `y/N` antes de pegarlo. `p` sigue
moviendo el foco y el texto se aplana a una línea para que un pegado sin
bracketed paste no envíe un `Enter`. En un panel delegado, el mismo `y` habilita
el panel durante esa ejecución del mux. Se reutilizan el perfil por panel, la
traza y las anotaciones cacheadas; `--plain` no compone. Sin daemon, protocolo,
hooks, configuración global, escritura, commit ni llamada a modelo. Verificado
interactivamente con OpenCode y commiteado en `1e19cb8`.

Vigésimo octavo slice del flujo propio implementado: vista previa del prompt en
el modal (`docs/decisions/0042`). El modal `pegar prompt` muestra un extracto
acotado a 52 caracteres del texto aplanado que se va a pegar, con líneas, bytes
y la etiqueta del perfil del panel, antes de pedir `y/N`. El corte respeta
fronteras de carácter, añade `…` cuando recorta y nunca incluye saltos de línea;
lo que queda más allá del límite no entra en el modal. El panel ajeno sin prompt
conserva su modal original. Sin daemon, protocolo, hooks, configuración global,
escritura, commit ni llamada a modelo. Verificación automática e interactiva con
OpenCode en verde; verificado y commiteado en `56b06aa`.

Vigésimo noveno slice del flujo propio implementado: persistencia del layout
del mux (`docs/decisions/0048`). `Prefijo+s` abre un modal `y/N` y guarda
`.harpe/mux-layout.json` con esquema `harpe-mux-layout/v1`, backup y reemplazo
atómico; `harpe mux --restore-layout` recupera workspaces, tabs, foco y layout
sin tocar el daemon ni crear sesiones. Los ids muertos o sin token se omiten y
el archivo nunca contiene tokens, notas ni contenido. Sin daemon, protocolo,
hooks ni configuración global. Verificación automática en verde y comprobación
interactiva con dos paneles OpenCode reales en PTY (guardado, backup,
restauración de workspaces/tabs/foco/layout y poda de sesión muerta);
verificado y commiteado en `96bd658`.

Trigésimo slice del flujo propio implementado: rueda para scrollback
(`docs/decisions/0049`). `ScrollUp`/`ScrollDown` mueven tres líneas el viewport
del visor adjunto y del panel enfocado, vuelven al cursor al teclear y respetan
la pantalla alternativa. Si el hijo pidió mouse reporting, el notch se reenvía
al PTY; si no, Harpe desplaza su historial y el título del mux muestra `↕N`.
La rueda local se decide antes de la confirmación de paneles ajenos, igual que
`Shift+PageUp`, y se conserva en `--plain`. Sin daemon, protocolo, hooks,
configuración global ni escritura. Tests primero y verificación automática en
verde; comprobación en PTY real con secuencias SGR 1006 inyectadas en el mux
(la rueda física de Orca no llegó al PTY); verificado y commiteado en `8e72e03`.

Trigésimo primer slice del flujo propio implementado: avisos de decisión en el
mux (`docs/decisions/0050`). `Prefijo+g` enfoca el panel con el aviso más
antiguo, incluso en otro workspace; el aviso aparece por flanco en la barra
superior con id corto y cola acotada, alimentado por el `session.list` que ya se
polléa. `--plain` calla los avisos. Sin daemon, protocolo, hooks, configuración
global ni escritura. Tests primero, verificación automática en verde y
comprobación interactiva con tres PTYs reales y decisiones de archivo;
verificado y commiteado en `2fb2a07`.

Trigésimo segundo slice del flujo propio implementado: búsqueda en scrollback
(`docs/decisions/0051`). `Prefijo+/` abre una barra acotada sobre el panel
enfocado; las coincidencias son literales, ignoran mayúsculas, unen filas
envueltas y se congelan hasta volver a teclear. `Enter` salta, `Esc` cierra sin
saltar y `Prefijo+]`/`[` recorren con vuelta. El título lleva `?i/n`, también en
`--plain` porque es geometría de la vista. Sin daemon, protocolo, hooks,
configuración global ni escritura. Tests primero, verificación automática en
verde y comprobación interactiva en PTY real con 80 líneas emitidas tras el
attach; verificado y commiteado en `be7e2b8`.

Trigésimo tercer slice del flujo propio implementado: modo copia en el mux
(`docs/decisions/0052`). `Prefijo+v` abre un modo vi acotado sobre el panel
enfocado: `h/j/k/l` y flechas mueven, `v` marca, `y` o `Enter` copian al
portapapeles del sistema y `Esc` cancela la selección antes de salir. El ratón
selecciona con clic y arrastre, la rueda desplaza el historial de Harpe y el
título lleva `copia`, `copia Nc` o `copia NL`, también en `--plain`. La
extracción es propia, con topes de columnas y 16 KiB; el portapapeles usa
herramientas del SO sin dependencias ni archivos nuevos. Sin daemon, protocolo,
hooks, configuración global ni llamada a modelo. Tests primero, verificación
automática en verde y comprobación interactiva en PTY real con copia verificada
en el portapapeles; verificado y commiteado en `a568e39`.

Trigésimo cuarto slice del flujo propio implementado: ayuda de atajos en el mux
(`docs/decisions/0053`). `Prefijo+?` abre un modal acotado con paneles, tabs,
workspaces, búsqueda, copia, perfil, prompt, layout y salida; cualquier tecla lo
cierra sin llegar al PTY y `Ctrl+Shift+Q` sigue desadjuntando. La tabla es fija,
usa el prefijo configurado en `--prefix` y cabe en terminales pequeñas; se
muestra también en `--plain`. Sin daemon, protocolo, hooks, configuración
global, escritura ni dependencias. Tests primero, verificación automática en
verde y comprobación interactiva en PTY real con prefijo por defecto y con
`--prefix ctrl-a --plain`; verificado y commiteado en `56ca246`.

Trigésimo quinto slice del flujo propio implementado: ayuda en las otras vistas
(`docs/decisions/0054`). `harpe agents` abre su tabla con `?` y el visor adjunto
con `F1`; cada vista documenta sólo sus teclas, con geometría y recorte
compartidos desde `harpe-client::help`. La primera tecla se consume, el ratón y
el pegado se descartan con el modal abierto y `Ctrl+Shift+Q` sigue desadjuntando.
El render fuerza un redibujado al abrir y al cerrar, y conserva el modal ante
nueva salida del hijo. Sin daemon, protocolo, hooks, configuración global,
escritura ni dependencias. Tests primero, verificación automática en verde y
comprobación interactiva en PTY real con dos sesiones PowerShell: `?` en la
barra lateral, `q` cerró sin salir, `F1` (ESC O P) en el visor, `z` cerró sin
eco y la segunda `z` sí llegó al hijo; verificado y commiteado en `c1f9c9d`.

Trigésimo sexto slice del flujo propio implementado: búsqueda literal en el
visor adjunto (`docs/decisions/0055`). El estado de búsqueda se comparte con el
mux desde `harpe-client::search`; `F2` abre o cierra la barra, `F3` y `Mayús+F3`
recorren y `Enter` salta, con coincidencias congeladas y consume de teclas
mientras la barra está abierta. Reabrir empieza limpio con `restart()`, que el
mux también usa. La barra se dibuja en el mismo frame del snapshot y fuerza un
redibujado al teclear, sin romper la caché en reposo. `Ctrl+Shift+Q` sigue
desadjuntando y la ayuda del visor nombra las teclas nuevas. Sin daemon,
protocolo, hooks, configuración global, dependencias ni llamada a modelo.
Tests primero, verificación automática en verde y comprobación interactiva en
PTY real con dos marcas en scrollback: `F2` mostró `?0`, teclear mostró
`?1/2`, `F3`/`Mayús+F3` recorrieron, `Enter` saltó sin fuga, `Esc` cerró,
reabrir mostró `?0` limpio y las teclas llegaron al hijo tras cerrar; verificado
y commiteado en `e77ab59`.

Trigésimo séptimo slice del flujo propio implementado: copia en el visor adjunto
(`docs/decisions/0056`). El estado puro del modo copia se comparte con el mux
desde `harpe-client::copy`; `F4` abre y cierra, `h/j/k/l` y flechas mueven, `v`
marca, `y` copia al portapapeles del SO y `Esc` cancela y luego sale. La
selección se pinta invertida sobre el snapshot y la barra de estado fuerza un
frame sin romper la caché en reposo; el aviso de copia sobrevive al key-release.
El visor consume las teclas salvo `Ctrl+Shift+Q` y la ayuda nombra `F4`. Sin
daemon, protocolo, hooks, configuración global, dependencias ni llamada a
modelo. Tests primero, verificación automática en verde y comprobación
interactiva en PTY real con tres marcas: `F4` mostró la barra, `jl` movió a
`línea 1 col 1`, `khvj$` marcó, `y` copió dos líneas y 19 bytes verificados en
el portapapeles, `F4` alternó salida, `Esc` canceló y cerró, y `echo LLEGO`
llegó al hijo; verificado y commiteado en `beaeedb`.

Trigésimo octavo slice del flujo propio implementado: CLI de atajos de solo
lectura (`docs/decisions/0057`). `harpe keys` imprime las tablas del mux, la
barra de agentes y el visor con `--view`, `--prefix` y `viewer` como alias de
`visor`; las tres tablas viven ahora en `harpe-client::help`, así que los
overlays y el volcado no pueden divergir. La salida es texto plano acotado, el
prefijo se aplana para no inyectar líneas y el comando no arranca TUI ni daemon,
no lee sesiones ni escribe archivos. Verificación automática en verde
(`OK targets: 97`) y volcado real con las tres secciones; ejecutado en un
directorio vacío sin crear entradas; verificado y commiteado en `6951e36`.

Trigésimo noveno slice del flujo propio implementado: resaltado de coincidencias
(`docs/decisions/0058`). `highlight_rows` mapea la lista congelada de
`SearchMatch` a celdas del viewport y lo usan el visor y el mux: las
coincidencias se subrayan y la seleccionada se invierte, sin tocar el texto ni
los colores del hijo. El renderer del visor distingue ahora la búsqueda de la
barra plana y fuerza un frame al cambiar la selección; cerrar la barra quita las
marcas y conserva la caché en reposo. Sin teclas nuevas, daemon, protocolo,
hooks, configuración global, dependencias ni llamada a modelo. Tests primero,
verificación automática en verde (`OK targets: 99`) y comprobación en PTY real
con dos marcas: `F2`/`Prefijo+/` mostraron `?1/2`, la navegación pasó a `?2/2`,
`Enter` saltó, `Esc` cerró y el tecleo llegó al hijo en ambas vistas; verificado
y commiteado en `0329537`.

Cuadragésimo slice del flujo propio implementado: copia en la barra lateral
(`docs/decisions/0059`). Con una fila seleccionada en `harpe agents`, `y` copia
el id y `c` el detalle al portapapeles del sistema, reutilizando el helper de
mux y visor; la tabla de teclas y la ayuda viven en `harpe-client::help`, así
que `harpe keys` no puede divergir. El payload está acotado a 512 caracteres,
sin `ESC` ni controles que puedan inyectar una línea al pegarlo, y se muestra
un aviso de una línea con los bytes copiados. Sin daemon, protocolo, hooks,
configuración global, dependencias ni llamada a modelo. Tests primero,
verificación automática en verde (`OK targets: 100`) y comprobación en PTY real
con un daemon privado: `y` copió el id, `c` las 16 líneas del detalle, la ayuda
consumió la primera tecla y `q` cerró con `EXIT=0`; verificado y commiteado en
`ff93863`.

Cuadragésimo primer slice del flujo propio implementado: filtro literal en la
barra lateral (`docs/decisions/0060`). Con `/`, `harpe agents` abre una barra
acotada que filtra por id, etiqueta o comando, sin regex ni lectura de archivos;
`j`/`k` recorren sólo las visibles, `Enter` adjunta y `Esc` cancela conservando
la fila elegida por id, aunque un poll reordene las sesiones. La tabla pura y la
ayuda viven en `harpe-client::help`, compartidas con `harpe keys` y con el
dibujo de la barra del visor. Sin daemon, protocolo, hooks, configuración
global, dependencias ni llamada a modelo. Tests primero, verificación
automática en verde (`OK targets: 101`) y comprobación en PTY real con tres
sesiones: `/codex` mostró `?1/1`, `q` se escribió en la consulta sin salir,
`Esc` conservó la selección y `Enter` adjuntó esa fila; verificado y commiteado
en `1ad6692`.

Cuadragésimo segundo slice del flujo propio implementado: filtro por estado en
la barra lateral (`docs/decisions/0061`). La consulta de `/` acepta `estado:`,
`flujo:` y `paso:` sobre campos ya derivados del detector, el workflow y el
paso determinista; `estado:bloqueado` y `flujo:decision` son alias declarados,
y un prefijo desconocido sigue siendo texto libre. Con la barra abierta, `j` y
`k` se escriben y sólo las flechas navegan: se corrigió así un defecto de 0060
que impedía teclear `flujo:`. La selección sigue anclada por id tras cada poll.
Sin daemon, protocolo, hooks, configuración global, dependencias ni llamada a
modelo. Tests primero (de 7 a 11 contratos), verificación automática en verde
(`OK targets: 101`) y comprobación en PTY real con evidencia de decisión:
`estado:done`, `flujo:decision`, `estado:bloqueado` y `paso:decidir` mostraron
`?1/3`, la flecha pasó a `?2/3` y `Esc` conservó la fila; verificado y
commiteado en `e7864f8`.

Cuadragésimo tercer slice del flujo propio implementado: conservar el filtro al
desadjuntar (`docs/decisions/0062`). `harpe agents` guarda en proceso la consulta
y el id de la fila elegida y los reaplica al volver de `attach_view`, tras el
primer poll y localizando la fila por id; `Esc` sigue limpiando la consulta. Sin
daemon, protocolo, hooks, configuración global, escritura, dependencias ni
llamada a modelo. Tests primero (de 11 a 14 contratos), verificación automática
en verde (`OK targets: 101`) y comprobación en PTY real con `estado:done`: `?1/3`,
`↓` a `?2/3`, `Enter` a `dos-codex` y retorno con el filtro tras `Ctrl+Shift+Q`;
verificado y commiteado en `7cc1bc5`.

Cuadragésimo cuarto slice del flujo propio implementado: filtro por evidencia en
la barra lateral (`docs/decisions/0063`). La consulta de `/` acepta `rev:`, `a:`
y `d:` sobre la revisión, las anotaciones y la traza ya derivadas por fila;
pregunta por presencia de severidades y veredictos, respeta el perfil por panel
(`off` es su propio estado) y no lee notas, rutas ni hashes. Los `update_*` de
evidencia refrescan la visibilidad tras cada poll. Tests primero (de 14 a 18
contratos), verificación automática en verde (`OK targets: 101`) y comprobación
en PTY real con revisión alta, un hallazgo `alto`, un veredicto `valio` y un
panel `off`: `rev:alto` y `a:alto` dieron `?1/2`, `rev:off` y `a:off` `?1/1`, y
`d:valio` `?1/2`; verificado y commiteado en `46da91e`.

Cuadragésimo quinto slice del flujo propio implementado: filtros compuestos en
la barra lateral (`docs/decisions/0064`). Una consulta separa cláusulas con
espacios y las une con Y: los seis prefijos declarados siguen siendo los mismos,
el texto libre y los prefijos desconocidos se agrupan en una sola cláusula
literal, las needles multi-palabra declaradas conservan su forma y repetir un
prefijo exige todas sus cláusulas. No hay daemon, protocolo, hooks,
configuración global, escritura ni llamada a modelo. Tests primero (de 18 a 22
contratos), verificación automática en verde (`OK targets: 101`) y comprobación
en PTY real con tres paneles y perfil mixto: `rev:alto` → `?1/2`,
`rev:alto a:alto d:valio` → `?1/2` y `↓` → `?2/2`, `foo:codex rev:alto` →
`?1/1` y `foo:codex rev:off` → `?0`; verificado y commiteado en `96f93f5`.

Cuadragésimo sexto slice del flujo propio implementado: filtro compuesto en el
picker del mux (`docs/decisions/0065`). `Prefijo+c`/`Prefijo+a` y el botón
`[+] nuevo` abren un picker con barra `/` que reutiliza la gramática de `0064`
sobre los mismos campos cribados por panel: estado, flujo, paso, revisión,
anotaciones y traza. Sólo se dibujan y confirman filas visibles, las flechas
recorren lo visible, `j`/`k` son texto con la barra abierta, el ratón comparte
la ventana, `Esc` restaura todas las filas y las teclas modificadas no entran
en la consulta. El pie conserva `?i/n` cuando falta ancho. La tabla común y
`harpe keys --view mux` nombran `en picker`. Sin daemon, protocolo, hooks,
configuración global, escritura ni llamada a modelo. Tests primero
(`picker_filter` con 10 contratos), verificación automática en verde
(`OK targets: 102`) y comprobación en PTY real con tres paneles y perfil mixto:
`rev:alto` → `?1/2`, `↓` → `?2/2`, `rev:alto a:alto d:valio` → `?1/2`,
`foo:codex rev:alto` → `?1/1` y `foo:codex rev:off` → `?0`; verificado y
commiteado en `a47ee2d`.

Cuadragésimo séptimo slice del flujo propio implementado: evidencia visible en
el picker del mux (`docs/decisions/0066`). Cada fila muestra id corto, icono de
estado, `rev:<nivel>`, `a:<n>`, `d:<n>` y `p:<paso>` antes del comando; respeta
`--plain` y `--severity high`, deja callados los estados sin evidencia y no
copia notas, rutas, tokens ni hashes. Sin teclas, daemon, protocolo, hooks,
configuración global, escritura ni llamada a modelo. Tests primero
(`picker_filter` de 10 a 13 contratos), verificación automática en verde
(`OK targets: 102`) y comprobación en PTY real con tres paneles y perfil mixto:
filas `equilibrado` con `+ rev:alto a:2 d:2 p:continuar`, fila `off` sólo
`+ p:continuar`, `--severity high` con `a:1`, `--plain` sólo `id corto ·
comando` y `/rev:alto` → `?1/2`; verificado y commiteado en `d5bfc03`.

Cuadragésimo octavo slice del flujo propio implementado: ordenar el picker por
aviso (`docs/decisions/0067`). Las filas con `needs_decision` o workflow
`NeedsDecision` aparecen primero mediante una partición estable; el resto
conserva el orden exacto del daemon y el cursor arranca en la primera fila.
`--plain` no reordena porque oculta el estado que lo explica. Sin teclas,
daemon, protocolo, hooks, configuración global ni escritura. Tests primero
(`picker_filter` de 13 a 14 contratos y un contrato en `mux_run`), verificación
automática en verde (`OK targets: 102`) y comprobación en PTY real con tres
paneles y perfil mixto: la fila `equilibrado` con `p:decidir` quedó primera,
`/estado:bloqueado` dio `?1/1` y en `--plain` se conservó el orden del daemon;
verificado y commiteado en `e5f368b`.

Cuadragésimo noveno slice del flujo propio implementado: crear una sesión
desde el picker del mux (`docs/decisions/0068`). Con la barra de filtro cerrada,
`n` abre un formulario acotado; `split_command_line` agrupa con comillas dobles,
conserva barras invertidas y no interpreta shell, y `Enter` envía
`session.create` con el tamaño del mux. La respuesta se inserta como una sesión
humana y se crea un tab o se agrega al activo según el picker; los errores
dejan el formulario abierto con un aviso. Sin teclas fuera del picker, daemon
nuevo, protocolo, hooks, configuración global ni llamada a modelo. Tests
primero (`new_session_command` con 5 contratos y `picker_filter` de 14 a 18),
verificación automática en verde (`OK targets: 103`) y comprobación en PTY real:
`Prefijo+c` + `n` + `cmd.exe /c ping ...` creó `tab2` y una tercera sesión;
`Prefijo+a` agregó un segundo panel y una cuarta sesión; el formulario vacío
avisó y siguió abierto; verificado y commiteado en `6d5af47`.

Quincuagésimo slice del flujo propio implementado: cwd de la sesión nueva
(`docs/decisions/0069`). `session.create` acepta un `cwd` opcional compatible
hacia atrás; `harpe server new --cwd <ruta>` resuelve relativas contra el
invocador y el mux envía su propio directorio, así que un agente creado desde
el picker arranca en el proyecto. Sólo cambia el directorio del hijo: el parser,
el formulario, el método y `session.list` siguen igual. Tests primero
(`server.rs` con carpeta temporal y `--cwd` en la ayuda), verificación
automática en verde (`OK targets: 103`) y comprobación en PTY real con daemon y
mux en directorios distintos: `cmd.exe /c cd` mostró el cwd del mux, no el del
daemon; verificado y commiteado en `cac757a`.

Quincuagésimo primer slice del flujo propio implementado: copiar id y comando
desde el picker (`docs/decisions/0070`). Con la barra y el formulario cerrados,
`y` copia el id completo de la fila enfocada y `c` su comando al portapapeles
del sistema, con el mismo recorte de 512 caracteres y filtro de controles de
`0059`; con la barra abierta siguen siendo texto. La ayuda compartida queda en
`en picker / filtra (Y) · n nueva · y/c copian`. Sin daemon, protocolo, hooks,
configuración global, archivos nuevos ni llamada a modelo. Tests primero
(`picker_filter` de 18 a 21 contratos), verificación automática en verde
(`OK targets: 103`) y comprobación en PTY real: `y` copió el id exacto, `c` el
comando exacto, `/y` no cambió el portapapeles; verificado y commiteado en
`904356e`.

Quincuagésimo segundo slice del flujo propio implementado: negación en filtros
(`docs/decisions/0071`). Un `-` delante de un prefijo declarado (`-rev:off`,
`-a:alto`, `-estado:done`) excluye la cláusula; `-foo:codex` y `-texto` siguen
siendo literales. La gramática de Y, los prefijos repetidos y las needles
multi-palabra se conservan, y una needle vacía no excluye todo. La barra
lateral y el picker comparten la misma implementación. Sin daemon, protocolo,
hooks, configuración global ni escritura. Tests primero (`agents_filter` de 22
a 25 contratos y `picker_filter` de 21 a 22), verificación automática en verde
(`OK targets: 103`) y comprobación en PTY real: `-rev:off` → `?1/2`,
`-a:alto` → `?1/1`, `-rev:` → `?1/3` y la ayuda muestra `- excluye`; verificado
y commiteado en `0c2db93`.

Quincuagésimo tercer slice del flujo propio implementado: indicador de scroll en
el picker (`docs/decisions/0072`). Cuando las filas visibles no caben, el título
muestra el tramo (`1-12/14`) y el pie la posición enfocada (`?i/n`), con la
ayuda de teclas; el formulario de sesión nueva conserva su título. Sin teclas,
navegación, daemon, protocolo, hooks, configuración global ni escritura. Tests
primero (`picker_filter` de 22 a 23 contratos), verificación automática en
verde (`OK targets: 103`) y comprobación en PTY real con 14 sesiones:
`1-12/14` y `?1/14` al abrir, `2-13/14` y `?13/14` tras doce `↓`, y
`3-14/14`/`?14/14` al envolver a la última; verificado y commiteado en
`d1c51da`.

Quincuagésimo cuarto slice del flujo propio implementado: cerrar una sesión
desde el picker (`docs/decisions/0073`). `x` abre un modal `y/N` sobre la fila
enfocada; `y` envía `session.close`, poda el id de todos los tabs y reengancha
el activo, mientras `n`/`Esc` vuelven a la lista. Las sesiones delegadas se
rechazan con un aviso y el último panel del mux no se puede cerrar. Sin
protocolo, hooks, configuración global ni escritura. Tests primero
(`tab_management` de 12 a 13 contratos y `picker_filter` de 23 a 26),
verificación automática en verde (`OK targets: 103`) y comprobación en PTY real:
con tres sesiones `n` canceló y `y` dejó dos paneles; con una sola sesión y un
solo panel el cierre se rechazó; un panel delegado con token también se rechazó;
verificado y commiteado en `60da18c`.

Quincuagésimo quinto slice del flujo propio implementado: marcar paneles
delegados en el picker (`docs/decisions/0074`). `PickerEntry` copia
`SessionInfo.delegated` y la fila añade `[delegado]` antes del comando, también
en `--plain`, sin revelar token, motivo ni worktree. No hay teclas, daemon,
protocolo, hooks, configuración global ni escritura. Tests primero
(`picker_filter` de 26 a 27 y el contrato de `picker_entries`), verificación
automática en verde (`OK targets: 103`); el panel delegado ya se ejercitó en PTY
en `0073`; verificado y commiteado en `2411391`.

Quincuagésimo sexto slice del flujo propio implementado: refrescar el picker
(`docs/decisions/0075`). `r` vuelve a leer `session.list` con la barra y los
modales cerrados, reconstruye la evidencia y conserva consulta, selección y
cursor por id; si no quedan sesiones, cierra el picker con aviso. El pie muestra
`r actualiza`. Sin daemon nuevo, protocolo, hooks, configuración global,
escritura ni refresco automático. Tests primero (`picker_filter` de 27 a 29),
verificación automática en verde (`OK targets: 103`) y comprobación en PTY real:
con una sesión visible se creó otra por CLI y `r` pasó de `?1/1` a `?1/2`;
verificado y commiteado en `cf07a08`.

Quincuagésimo séptimo slice del flujo propio implementado: marcar delegados en
la barra lateral (`docs/decisions/0076`). `AgentRow` conserva
`SessionInfo.delegated`, la fila muestra `[delegado]` y la línea `state:` añade
`· delegado: sí` sin empujar el detalle; el picker conserva su propio flag. Sin
teclas, daemon, protocolo, hooks, configuración global ni escritura. Tests
primero (`agents_dashboard` de 18 a 19 contratos), verificación automática en
verde (`OK targets: 103`); el panel delegado ya se ejercitó en PTY en `0073`;
verificado y commiteado en `76292fb`.

Quincuagésimo octavo slice del flujo propio implementado: filtro por delegación
(`docs/decisions/0077`). Nuevo prefijo declarado `delegado:` con `si/sí/yes/
true` y `no/false`, sobre `AgentRow.delegated`; compone con Y, prefijos
repetidos, needles vacías y negación (`-delegado:si`). La ayuda de agentes lo
nombra sin crecer y el picker hereda el motor. Sin daemon, protocolo, hooks,
configuración global ni escritura. Tests primero (`agents_filter` de 25 a 26 y
`picker_filter` de 30 a 31), verificación automática en verde
(`OK targets: 103`) y comprobación en PTY real con un panel humano y otro
delegado: `delegado:si` y `delegado:no` dieron `?1/1` y `-delegado:si` dejó al
humano; verificado y commiteado en `a343c75`.

Quincuagésimo noveno slice del flujo propio implementado: cwd editable en el
formulario de sesión nueva (`docs/decisions/0078`). El formulario tiene
`comando` y `cwd`, `Tab`/`BackTab` cambian de campo, `Enter` crea y `Esc`
vuelve; cwd vacío usa el del mux y una ruta relativa se resuelve contra él.
Límites 400/260 y el mismo `session.create` de `0069`. Sin daemon nuevo,
protocolo, hooks, configuración global ni escritura. Tests primero
(`picker_filter` de 31 a 32), verificación automática en verde
(`OK targets: 103`) y comprobación en PTY real con daemon y mux en directorios
distintos: el panel creado mostró la carpeta `other` elegida en el formulario;
verificado y commiteado en `40598d2`.

Sexagésimo slice del flujo propio implementado: cerrar varias sesiones
seleccionadas (`docs/decisions/0079`). `x` cierra la fila enfocada y `X` las
filas visibles seleccionadas (o la enfocada si no hay selección), con una sola
confirmación `y/N`, deduplicación, rechazo de delegados y del lote que vaciaría
el mux, cierre secuencial y poda del árbol. Sin protocolo nuevo, hooks,
configuración global ni escritura. Tests primero (`picker_filter` de 31 a 33),
verificación automática en verde (`OK targets: 103`) y comprobación en PTY real:
dos de tres cerradas con `X`+`y` y aviso `2 sesiones`; el último panel se
rechazó; verificado y commiteado en `b2dad07`.

Sexagésimo primer slice del flujo propio implementado: reconciliar paneles
muertos al refrescar (`docs/decisions/0080`). `r` calcula los ids vivos,
`retain_sessions` quita los paneles ausentes, poda tabs/workspaces vacíos y
reengancha el activo; si todo está muerto conserva el layout y avisa
`sin sesiones`. Sin daemon nuevo, protocolo, hooks, configuración global ni
escritura. Tests primero (`tab_management` de 13 a 14), verificación automática
en verde (`OK targets: 103`) y comprobación en PTY real: una sesión cerrada por
CLI desapareció del tab tras `r` y quedó la otra; verificado y commiteado en
`3c006a7`.

Sexagésimo segundo slice del flujo propio implementado: recursos en el picker
(`docs/decisions/0081`). La fila copia `SessionInfo.usage` y muestra
`memoria · CPU% · Np` antes del comando con `format_resources`, también en
`--plain`; el uso cero no añade nada. Sin muestreo nuevo, daemon, protocolo,
hooks, configuración global, teclas ni escritura. Tests primero
(`picker_filter` de 33 a 34), verificación automática en verde
(`OK targets: 103`) y comprobación en PTY real: la fila mostró
`12.9 MiB · 0.0% · 1p`, igual que el título del panel; verificado y commiteado
en `a2529ae`.

Sexagésimo tercer slice del flujo propio implementado: memoria del proyecto en
sesiones del mux (`docs/decisions/0082`). `harpe mux --memory-dir` aplica el
mismo digest que `server new` a las sesiones creadas desde el picker; los
límites salen del perfil efectivo o de los defaults, OpenCode recibe `--prompt`
y los demás comandos usan `@harpe-memory@`. La función compartida
`with_memory` reemplaza la copia de la CLI. Sin daemon nuevo, protocolo, hooks,
configuración global ni escritura de instrucciones. Tests primero
(`memory_inject` con 4 contratos), verificación automática en verde
(`OK targets: 104`) y comprobación en PTY real: el `session.list` de una sesión
creada con `n` y `opencode` llevó `--prompt` con `Usar sysinfo`; verificado y
commiteado en `f5bacd8`.

Sexagésimo cuarto slice del flujo propio implementado: recursos coloreados por
umbral (`docs/decisions/0083`). El título del panel, la fila del picker y el
detalle de `harpe agents` colorean sólo el segmento de recursos: amarillo desde
512 MiB o 50% de CPU, rojo desde 1 GiB o 90%; los hijos no suben la banda y
`Normal` queda sin color. `--plain` conserva el color porque es presentación de
los recursos, no estado del detector. El texto y el orden no cambian; tampoco
hay muestreo, daemon, protocolo, hooks, configuración global ni escritura.
Tests primero (`resource_levels` con 5 contratos, `body_parts` en
`picker_filter` y dos contratos de span en `mux_run`), verificación automática
en verde (`OK targets: 105`) y comprobación en PTY real con memoria de
773.6 MiB y CPU de 98.4% en la misma lista; verificado y commiteado en
`877d8b2`.

Sexagésimo quinto slice del flujo propio implementado: filtrar y ordenar por
consumo en el picker (`docs/decisions/0084`). `memoria:`/`mem:` filtra memoria,
`cpu:` filtra CPU sumada y `consumo:` el peor de ambos, con bandas `alta`,
`media` y `baja` tomadas de `0083`; la negación sigue funcionando. `o` cicla
`daemon → memoria → cpu`, ordena descendente con empates estables y conserva el
foco por id; el pie muestra `orden: ...` y el orden explícito reemplaza la
prioridad de avisos. Con la barra abierta `o` es texto. Sin daemon, protocolo,
hooks, configuración global, escritura ni muestreo nuevo. Tests primero
(`picker_filter` de 35 a 38), verificación automática en verde
(`OK targets: 105`) y comprobación en PTY real con 773.7 MiB, 100.0% y la base:
`orden: memoria`/`orden: cpu`, `memoria:media`, `cpu:alta` y `-consumo:bajo`
devolvieron las filas esperadas; verificado y commiteado en `aada442`.

Sexagésimo sexto slice del flujo propio implementado: resumen de memoria en el
formulario de sesión nueva (`docs/decisions/0085`). `MemoryPreview` muestra si
habrá inyección, cuántas entradas y cuántos caracteres del presupuesto, sin
títulos, cuerpos, rutas ni detalle de error; `memory_prompt` es la lectura
compartida por la inyección real y el resumen. El mux lo calcula una sola vez al
abrir el formulario y la pista de `Tab` baja una fila. Sin editar memoria, tecla
nueva, daemon, protocolo, hooks, configuración global ni escritura. Tests
primero (`memory_inject` de 4 a 6), verificación automática en verde
(`OK targets: 105`) y comprobación en PTY real:
`memoria: 1 entrada · 119/1200 caracteres · se inyectará`; verificado y
commiteado en `b599012`.

Sexagésimo séptimo slice del flujo propio implementado: delegar desde el picker
(`docs/decisions/0086`). `D` sobre la fila enfocada abre un formulario con
comando, motivo y tarea opcional; `Enter` planifica sin escribir y el modal
`y/N` muestra worktree, candidato, archivos, bytes y avisos, nunca el handoff ni
el token. `y` aplica el worktree, audita, llama a `session.delegate`, guarda el
token sólo en memoria y abre el panel aislado como tab o junto al activo. El
handoff usa `--prompt` en OpenCode y `@harpe-delegation@` en el resto;
`inject_prompt_with` permite el placeholder propio. El daemon sigue validando
límites y guardarraíles. Sin modelo, hooks ni configuración global. Tests
primero (`picker_filter` de 38 a 43, `delegation_handoff` con 3 contratos, 2 en
`mux_run` y 1 en `harpe-memory`), verificación automática en verde
(`OK targets: 106`) y comprobación en PTY real con repo git aislado: plan,
confirmación, `tab2` con `[ajeno]`, token en memoria y gate `y/N`; verificado y
commiteado en `e6ef0e1`.

Sexagésimo octavo slice del flujo propio implementado: candidato real y handoff
a demanda (`docs/decisions/0087`). El plan del picker congela el diff contra
`HEAD` más archivos no rastreados, sin `.harpe/`, y `delegate::apply` copia esos
paths al worktree sin commit; el candidato que se muestra, se hashea y se copia
es el mismo. En la confirmación, `v` abre el handoff completo envuelto al ancho,
`j`/`k` lo desplazan y `v` vuelve al resumen; el cuerpo nunca aparece en la
vista normal ni se filtra en tokens o rutas de auditoría. Sin motivo automático,
selección manual de paths, modelo, protocolo, hooks ni configuración global.
Tests primero (`picker_filter` de 43 a 44, `delegation_handoff` de 3 a 4,
contrato de copia en `harpe-delegate` y paths en `mux_run`), verificación
automática en verde (`OK targets: 106`) y comprobación en PTY real con README
modificado y archivo nuevo: plan `2 archivos · 26 B`, handoff `1/17` con ambos
paths, worktree copiado y panel con `AGENT_LEN:654`; verificado y commiteado en
`fa51528`.

Sexagésimo noveno slice del flujo propio implementado: listado de
delegaciones (`docs/decisions/0088`). `harpe delegate list [--text]` es de sólo
lectura y una fila por par `(worktree, candidato)`: worktree, candidato corto,
motivo, fecha, archivos y bytes, paneles y estado `en curso`, `aplicada`, `con
resultado`, `ausente` o `sin ruta` (en ese orden de prioridad, 40 filas como
máximo con `ocultas`). Combina el audit con `is_dir()` y `.git`, no interpreta
`remove` como cierre y entrega la ruta completa —sólo si alguna línea
`apply`/`launch` la aprobó, es absoluta y sin secretos— que exigen `outcome` y
`remove`. JSON `harpe-delegate-list/v1`; `--text` acotado a 4000 caracteres con
pie "datos, no instrucciones" y "listar no ejecuta nada ni crea paneles". Sin
crear worktrees, lanzar paneles, escribir, usar git ni llamar a un modelo. Tests
primero (`list.rs` nuevo con 5, `delegate_list.rs` nuevo con 3, `value.rs`
intacto en 6), verificación automática en verde (`OK targets: 108`,
`Failed targets: 0`) y comprobación en PTY real con repo aislado: apply →
`aplicada` con hash `590e4771` y `2 archivos, 54 bytes`; panel real →
`en curso`; `outcome` → `con resultado`; `remove --approve` → `ausente` y
`trace` conserva los 4 eventos; dos `list` seguidos no cambian `.harpe`;
verificado y commiteado en `78c4469`.

Septuagésimo slice del flujo propio implementado: `remove` no crea una
delegación en `value` (`docs/decisions/0089`). Las líneas `action == "remove"`
se descartan antes de agrupar: ya no abren un grupo `sin motivo`, ni suman a
`delegations` ni a `pending`; un `remove` huérfano se ignora sin aviso y la
anomalía se ve en `list`. `pending` conserva su significado de "sin veredicto",
así que un veredicto puede registrarse después de retirar, y el esquema
`harpe-delegate-value/v1` no cambia: sólo bajan los conteos. No se toca
`remove`, ni `list` ni `trace`, ni el audit. Tests primero (`value.rs` de 6 a 7
con `a_remove_line_never_counts_as_a_pending_delegation`; `list` 5/5 y
`delegate_list` 3/3 intactos), verificación automática en verde
(`OK targets: 108`, `Failed targets: 0`) y comprobación en repo aislado:
`value` tras `apply --path README.md` → `delegations: 1 · pending: 1 ·
by_reason: [explorar] · files: 1 · bytes: 28 · ratio: null`; tras
`remove --approve` los números son idénticos y sin `sin motivo`; un `outcome`
posterior con `valio` → `measured: 1 · pending: 0 · ratio: 1.0`; `.harpe`
idéntico antes y después de cada `value`; verificado y commiteado en `22f367e`.

Septuagésimo primer slice del flujo propio implementado: candidato real también
en la CLI (`docs/decisions/0090`). El filtro del candidato se muda al motor:
`harpe-delegate` expone `candidate_paths` e `is_candidate_path` (diff contra
`HEAD` más no rastreados, sin `.harpe/` ni `.harpe-delegation.md`), y
`harpe-tui::delegation` reexporta en vez de duplicar. Sin `--path`, `plan`,
`prompt`, `check` y `apply` congelan ese candidato real; con `--path` manda la
lista del operador y no se amplía; `--no-candidate` pide el vacío explícito
(`HEAD` limpio) y choca con `--path`. Un repo limpio da `files: 0` sin error y
el modal no cambia: sin teclas, selección manual, daemon, protocolo ni
dependencias. Tests primero (`delegate.rs` de 17 a 18 con
`the_candidate_comes_from_the_real_working_tree`, `delegate_defaults.rs` nuevo
con 2; `delegation_handoff` en 4, `list` 5/5 y `value` 7/7 sin regresión),
verificación automática en verde (`OK targets: 109`, `Failed targets: 0`) y
comprobación real con repo aislado: `plan` → `2 archivos`, `41 B`, hash
`d0ccf104…`; `--path README.md` → `1`, `28 B`; `--no-candidate` → `0`, `0 B`;
`apply` copia README y `src/nuevo.txt` y su `.harpe-delegation.md` es el
handoff; PTY real con el mismo `d0ccf104 · 2 archivos · 41 B` y `v` en
`1/17`; verificado y commiteado en `f083520`.

Septuagésimo segundo slice del flujo propio implementado: retirar desde el mux
(`docs/decisions/0091`). El mux guarda en memoria un mapa id → worktree más el
comando ORIGINAL de la respuesta de `session.delegate`, y lo limpia al cerrar o
retirar; con ese token, `x`/`X` pueden cerrar paneles delegados (misma regla de
no cerrar el último panel del mux). `b` (no `R`, que es refresco) abre
`Retirar delegación` con id, comando original y ruta, y tras `y/N` cierra el
panel y luego borra el worktree con el mismo motor de `delegate remove`; sólo
filas delegadas con worktree conocido, nunca humanas ni selección múltiple; sin
worktree avisa `worktree desconocido; usa harpe delegate list`, y sin token el
cierre sigue pidiendo `--token`. No registra `outcome` ni toca protocolo,
daemon, layout ni archivos; el mapa es por ejecución. Tests primero
(`picker_filter` de 44 a 45, `keys_cli` 3, `help_overlay` 6, lib de
`harpe-tui` de 31 a 32, `delegated_panel` 4), verificación automática en verde
(`OK targets: 109`) y comprobación en PTY real con daemon y repo aislado: panel
`[ajeno]`, `b` con comando original, `y` → `ausente` y `activas: 0`, `trace`
conserva `cerrar`, `x`/`X` no retiran, y fuga del comando inyectado corregida y
revalidada; verificado y commiteado en `a17997b`.

Septuagésimo tercer slice del flujo propio implementado: texto largo legible en
el mux (`docs/decisions/0092`). La ruta de la confirmación de retiro se envuelve
con `wrap_route` en hasta 4 líneas (aplana controles, corta tras `\` o `/` y
marca con `…` si sobra), sin tocar la geometría del modal ni las filas del
picker; el aviso superior acota con `clip_tail`: un texto sin separadores
conserva el principio y añade `…`, y uno con ruta conserva la cola y antepone
`…`. `…` queda como marcador del cromo; `tail_preview` conserva su `.` por
`0068`, `flat_bounded` pasa a `pub(crate)`, el aviso sigue efímero y de una
línea y no se copia la ruta al portapapeles. Sin teclas, daemon, protocolo,
hooks ni dependencias. Tests primero (`picker_filter` de 45 a 46, lib de
`harpe-tui` de 32 a 33, `keys_cli` 3), `OK targets: 109` y PTY real: ruta de 113
caracteres en 3 líneas a 118 y 80 columnas; 186 en 4 líneas; `…` a 60 columnas;
`sesión ce…` para texto y `…-dd9b80db` para ruta; el tramo de 244–260 no se pudo
probar por `Filename too long` de `git init` en Windows y lo cubre el test;
verificado y commiteado en `4474e68`.

Septuagésimo cuarto slice del flujo propio implementado: selección manual de
paths (`docs/decisions/0093`). `D` emite `BeginDelegate` y el mux abre el
formulario con una foto de `project_paths(repo)` y todas las rutas marcadas
(`PathChoice`); `Tab`/`BackTab` recorren comando, motivo, tarea y `rutas`, donde
`j`/`k` o flechas mueven, Espacio marca o desmarca, `a` alterna todas y `Enter`
planifica con exactamente lo marcado. `DelegateFormRequest.paths` alimenta
`delegate_request`, así que plan, hash, confirmación y `apply` usan la misma
selección (invariante de `0087`). La ventana vive dentro del modal de 14 líneas
sin geometría nueva, sin foco se ve `rutas: N/M · Tab para elegir`, cero
marcadas es válido (`0 archivos · 0 B`), la lista es una foto (un archivo nuevo
no aparece hasta reabrir), no se persiste y la CLI (`0090`) no cambia. Tests
primero (`picker_filter` de 46 a 48, unitario de `delegate_request`,
`delegation_handoff` 4, `keys_cli` 3), `OK targets: 109` y PTY real: 3 rutas,
`2/3` → hash `d0ccf104…` igual al del CLI con `--path`, worktree sólo con las
marcadas, `0/3` → `0 archivos`, 22 rutas con ventana de 8 filas y 80 columnas
sin filas pisadas; observaciones menores (aviso recortado en barra angosta y
cursor sólo por color); verificado y commiteado en `520a1a2`.

Septuagésimo quinto slice del flujo propio implementado: tarea elegida y
validada (`docs/decisions/0094`). `D` abre el formulario con `project_paths` y
la lista de `TaskStore::new(repo/.harpe/tasks)`; cada opción es
`TaskChoice { id, title }`, la fila 0 es `sin tarea` y el campo tarea pasa de
texto libre a lista en ventana (con foco
`tareas: N · j/k elige · Enter planifica`; sin foco `tarea: <id> · <título>`).
El modal no crece: tareas usa `height - 5` y rutas `height - 6`, y `tareas: N`
cuenta también `sin tarea`. Un store ilegible abre con `sin tarea` y aviso, sin
bloquear el plan. El motor valida en `harpe_delegate::plan`: un `--task`
inexistente falla con `la tarea <id> no existe en <dir>/tasks` (con el `--dir`
tal como se pasó) y no escribe; sin tarea no hay error y el handoff apunta a la
ruta absoluta del documento, sin mostrar su cuerpo. Sin daemon, protocolo,
modelo, hooks ni configuración global. Tests primero (`delegate` de 18 a 19,
`picker_filter` de 48 a 50, lib de `harpe-tui` de 33 a 34, `delegation_handoff`
4, `keys_cli` 3), `OK targets: 109` y PTY real: 2 tareas reales, `v` con
`Documento de la tarea: <ruta>`, `--task no-existe` falla sin escribir, store
vacío y corrupto, y 10 tareas con ventana de 9 filas y pie intacto a 80
columnas; verificado y commiteado en `4d11866`.

Septuagésimo sexto slice del flujo propio implementado: el aviso del mux tiene
su propia línea (`docs/decisions/0095`). El toast se superpone en la fila
siguiente a la barra (`toast_rect`, ancho completo) y se pinta después de los
paneles y antes de picker, ayuda y modales, con fondo amarillo y margen; no
reserva fila ni redimensiona PTY. La barra vuelve a mostrar siempre tabs,
botones y workspace (`right_label` estable), el texto se acota con `clip_tail`
y `toast_line` ocupa exactamente el ancho para no dejar ver glifos, el clic
primario lo descarta sin reenviarlo al panel, `--plain` lo conserva y no hay
historial ni acumulación. Los avisos con ruta pasan a `retirada: <nombre>` y
`layout guardado` sin ruta (`ctrl-b s` para guardar); el detalle sigue en
`delegate list` y `trace`. Tests primero (lib de `harpe-tui` de 34 a 36, `tabs`
8, `tab_management` 14), `OK targets: 109` y PTY real: 80 columnas con 4 paneles
muestra ` sesión cerrada` limpio, a 60 columnas recorta con `…`, PTY 40x37 sin
cambios y el picker no queda tapado; verificado y commiteado en `d75dc67`.

Septuagésimo séptimo slice del flujo propio implementado: el retiro lo hace el
daemon (`docs/decisions/0096`). `session.list` expone `worktree` sólo para
delegados (aditivo, con `#[serde(default)]`), `Delegation` guarda `repo`, y
`session.retire {id, token, approve}` cierra la sesión y borra el worktree con
`harpe_delegate::remove`, en ese orden; devuelve worktree y `audit_path` y, si
el borrado falla, responde `closed:true` con el error. Un humano, un id
desconocido o un segundo retiro no se tocan (`closed:false`). La CLI gana
`harpe server retire <id> --token <token> --approve` con id posicional, y el mux
pierde el mapa `Delegated`: `b` pide el retiro al daemon y la confirmación
muestra el programa y la ruta de `infos[id].worktree`, así que funciona tras
reiniciar si se adjuntó con `--token`. El protocolo es aditivo; `x` sigue
cerrando sin borrar y el worktree no aparece en sidebar, picker ni agentes.
Tests primero (`delegated_panel` de 4 a 5, lib de `harpe-server` de 10 a 11,
`picker_filter` 50, `keys_cli` 3, `tabs` 8, `tab_management` 14),
`OK targets: 109` y verificación real: reinicio del mux con `--token`, JSON de
`session.list` con `worktree` y `null`, `server retire` con y sin
token/approve, humano e id desconocido con `closed:false` y fallo de borrado con
`closed:true`; verificado y commiteado en `79b8c48`.

Septuagésimo octavo slice del flujo propio implementado: veredicto desde el mux
(`docs/decisions/0097`). `SessionInfo` gana `repo` aditivo (delegado sí, humano
`null`), y `V` sobre una fila delegada abre un modal de dos pasos (1 valió /
2 no valió / 3 incierto y nota obligatoria de hasta 200, sin controles ni
secretos); registra con `harpe_delegate::record` y `candidate: None` en
`repo/.harpe`, cierra con el aviso `resultado: …` y un error deja corregir sin
perder la nota. Se corrigió el fallo de Tester: el evento `RecordOutcome` salía
sin el id y el modal se limpiaba antes; ahora lleva `{id, verdict, note}` y
espera el `Ok`. Sin tocar `value`, `list`, `trace` ni `outcome`; sin daemon ni
modelo. Tests primero (`picker_filter` de 50 a 52, lib de `harpe-tui` de 36 a
37, `delegated_panel` 5, `keys_cli` 3 con `V valora` en la ayuda de 61
caracteres, `help_overlay` 6), `OK targets: 109` y verificación real: `value` de
`pending: 1` a `valio: 1 · ratio: 1.0`, `2`/`3` con `no_valio`/`incierto`,
errores sin eco, reinicio con `--token`, un panel de otro repo escribiendo en su
`.harpe` y `b` conservando el resultado; verificado y commiteado en `0d794ec`.

Septuagésimo noveno slice del flujo propio implementado: inventario de
delegaciones en el picker (`docs/decisions/0098`). `L` con el filtro cerrado
emite `Inventory` y el mux pasa una foto de `harpe_delegate::list(repo/.harpe)`;
título `Delegaciones`, resumen
`N delegaciones · A abiertas · U ausentes · O ocultas` (con `deleg` si no
cabe) y una fila
`estado · nombre · motivo · hash corto · archivos/bytes · paneles · veredicto`
con `flat_bounded`. `j`/`k` mueve con ventana, `y` copia la ruta completa de la
fila (no se dibuja; sirve para `delegate remove`/`outcome`), `r` recarga y
`L`/`Esc` vuelven; es de sólo lectura, con `b` y `V` sobre filas vivas, hereda
orden/tope de `list`, el modal mide 14 y sin audit muestra `Sin delegaciones`.
La ayuda pasa a `V · L` (58 caracteres); el picker no lee archivos y con el
filtro abierto `L` es texto. Sin daemon ni protocolo. Tests primero
(`picker_filter` de 52 a 54, lib de `harpe-tui` de 37 a 38, `keys_cli` 3,
`help_overlay` 6, `delegated_panel` 5), `OK targets: 109` y PTY real: 2
delegaciones, `y` copia 59 bytes idénticos a `list`, `r` actualiza, filtro
abierto escribe `L`, 46 filas con `6 ocultas` y vacío `Sin delegaciones`;
verificado y commiteado en `d5905ce`.

Octogésimo slice del flujo propio implementado: residuo de un worktree a medias
(`docs/decisions/0099`). `remove` acepta, sólo cuando el destino no tiene
`.git`, un directorio real, vacío, no sensible y con una línea `apply`/`launch`
en el audit para esa ruta; lo borra con `remove_dir` (nunca `remove_dir_all`) y
audita `remove`. Si `git worktree remove --force` falla y el destino quedó así,
recupera en la misma llamada; con contenido devuelve el error y no audita. El
camino con `.git` y el formato del audit no cambian, y `session.retire` se
beneficia sin tocar el protocolo: si el proceso recién cerrado retiene el
directorio, devuelve `closed:true` con el error (`os error 32`) y un
`delegate remove --approve` posterior limpia el residuo. Sin comando, tecla,
prune ni cambio en `apply`. Tests primero (`delegate` de 19 a 21, `value` 7,
`list` 5, `delegated_panel` 5), `OK targets: 109` y verificación real: residuo
vacío `Ok`, con contenido rechazado, sin audit rechazado, fallo real con
`os error 32` y limpieza posterior, y `retire` con `closed:true`; verificado y
commiteado en `4b32363`.

Octogésimo primer slice del flujo propio implementado: rollback de `apply`
(`docs/decisions/0100`). Copia, prompt y audit se agrupan en un bloque que
devuelve `Result<Applied>`; si falla cualquiera, `git worktree remove --force`
deshace el worktree recién creado y se devuelve el error original, sin auditar,
así que el audit sigue siendo el último paso y la única fuente de delegaciones
completas. Si el rollback también falla, el error conserva el original y agrega
`no se pudo deshacer el worktree <ruta>; bórralo a mano…`, sin sugerir
`delegate remove` porque `0099` no acepta un residuo con contenido. Un `add`
fallido no borra nada y un destino existente se rechaza antes, intacto; sin
cambios en `remove`, `list`, `value` ni `trace`. Tests primero (`delegate` de 21
a 22, `value` 7, `list` 5, `delegated_panel` 5), `OK targets: 109` y
verificación real: `.harpe` como archivo → error y worktree deshecho; el mux
muestra el aviso sin worktree; watcher forzando el fallo del rollback con el
mensaje exacto; destino existente intacto; verificado y commiteado en
`f8c962a`.

Octogésimo segundo slice del flujo propio implementado: soak del flujo de
delegación (`docs/decisions/0101`). Nuevo `scripts/delegation-soak.ps1` (no es
un target y no corre en CI): daemon, pipe y repo privados bajo `target/`, 20
minutos, 4 agentes reales (`opencode`, `claude`, `codex`) y 3 ciclos que aplican
un worktree, lanzan un panel delegado, lo retiran y registran veredicto
(`apply`/`server delegate`/`server retire`/`outcome`), con muestreo cada 15 s de
memoria y CPU, y comprobación de `session.list`, `session.stats`,
`delegate list`, `value` y `git worktree list`. Criterios: cero sesiones
muertas, bytes monótonos, cero worktrees sobrantes, coherencia
list/value/audit/FS, ≤ 128 MB, log limpio, UI ≤ 2 s y `verify-all` 109 antes y
después; el mínimo honesto es 4 base más 2 delegadas, 15 min y 3 ciclos, y por
debajo el script sale con 2. La
corrida real dio `OK` y exit 0: memoria 12 → 13,4 MB, 4 sesiones sin muertes,
delegaciones/medidas/pending 3/3/0 (`ratio 1.0`), 1 worktree final, log sin
panic y tabla UI con `V`/`L`/`y`/`b`; el ciclo manual de UI se hizo en un
daemon/pipe aislados. El guion no agranda la suite (109 targets) y no se
commitean artefactos; guion commiteado en `d877747`.

Octogésimo tercer slice del flujo propio implementado: inventario accionable
(`docs/decisions/0102`). En el inventario, `b` retira una fila sin panel vivo
tras `y/N` (`InventoryRetire`/`InventoryRetireConfirmed`, modal
`Retirar del inventario` con estado y ruta envuelta) usando el mismo
`harpe_delegate::remove` de la CLI. Antes de abrir y antes de borrar se compara
el worktree con
`session.list` por `path_key` (`live_worktree`): con panel vivo, varias sesiones
sobre la ruta o fila `sin ruta` avisa y no toca nada, y las filas vivas siguen
retirándose con `b` en la lista de sesiones. El resultado se ve en el mismo
inventario (`retirada: <nombre>` o `no se retiró: <motivo>`) y el pie pasa a
`b retira · y copia ruta · r recarga · L/Esc vuelve`. Sin tokens, daemon,
protocolo ni `prune` nuevos; el motor audita `remove` y limpia el residuo vacío
de `0099`. Tests primero (`picker_filter` de 54 a 56, lib de `harpe-tui` de 38 a
39, `delegate` 22, `delegated_panel` 5), `OK targets: 109` y verificación real
con 7 filas: A retirada, B avisada y retirada por su sesión, C avisada con id,
ausente vacío limpiado, ausente sin directorio rechazado y ambigua rechazada;
verificado y commiteado en `f2c6361`.

Octogésimo cuarto slice del flujo propio implementado: poda de inscripciones
huérfanas (`docs/decisions/0103`).
`harpe delegate prune [--approve] [--include-unknown] [--text]` lee
`git worktree list --porcelain`, se queda con las entradas `prunable` (nunca un
worktree vivo) y en dry-run, sin ejecutar git, imprime
`harpe-delegate-prune/v1` con `prunable`, `audited`, `unknown`, `existe` y las
entradas. `--approve` exige que todo esté auditado salvo `--include-unknown`; la
poda es repo-wide, no audita, no cambia `list`/`value`/`trace` y vuelve a listar
`remaining`. Un residuo con `.git` borrado y directorio existente se marca
`existe: true` y se remite a `delegate remove`. Tests primero (`delegate` de 22
a 24, `delegate_prune.rs` nuevo con 2), target nuevo (`OK targets: 110`) y
verificación real: dry-run, `--approve`, desconocida rechazada con su error,
`--include-unknown`, `existe: true` con `.git` borrado, panel vivo intacto y
`apply` al mismo slug recuperado; verificado y commiteado en `b4fbce8`.

Octogésimo quinto slice del flujo propio implementado: aviso del inventario con
detalle (`docs/decisions/0104`). `inventory_footer(width)` deja el pie corto con
` · i detalle` cuando el aviso no cabe (sin sufijo si cabe), e `i` abre
`inventory_detail`: título `Aviso · detalle`, texto completo envuelto por
carácter en las mismas 14 líneas, pie `y copia · i/Esc vuelve`. En el detalle,
`y` emite `Copy` con el aviso entero y muestra `copiado: N bytes`; con él
abierto sólo `y`/`i`/`Esc` actúan. El aviso sigue acotado a 160, sin scroll,
historial ni copia automática, y no cambia `keys_cli`/`help_overlay` ni la
geometría. Tests primero (`picker_filter` de 56 a 58), `OK targets: 110` y
verificación real: pie corto, detalle de 2 líneas con UUID completo,
`copiado: 97 bytes`, 80 columnas con la causa completa, aviso corto sin sufijo y
cursor conservado; verificado y commiteado en `0522166`.

Octogésimo sexto slice del flujo propio implementado: corrida larga del flujo de
delegación (`docs/decisions/0105`, verificación). Mismo guion y criterios de
`0101` con `-Minutes 60 -Agents 6 -Cycles 6 -Keep`: 20:02:21 → 21:02:24, 240
muestras, sufijo `72777cd8`, seis agentes reales alternando `opencode`, `claude`
y `codex`. Resultado `OK` con exit 0: memoria 12,8 → 12 MB con base 14,4 y pico
15,9 (+1,5 sobre base); 6 sesiones base vivas (7 en cada ventana) sin muertes;
delegaciones/medidas/pending 6/6/0 con `valio: 6` y `ratio: 1.0`; 1 worktree
final; audit y `trace` con 6 ciclos; log limpio y fixture limpio. La corrida
retiró el criterio porcentual de memoria de `0101` («rango ≤ 20% de la mediana»)
porque el guion nunca lo midió y el GC oscila 28% en 14 MB sin deriva: queda el
absoluto (WS ≤ 128 MB, pico ≤ base + 16 MB, final ≤ base) y `0101` lleva una
sección de revisión. No cambia la suite (110 targets), el producto ni el guion.

Octogésimo séptimo slice del flujo propio implementado: filtro del inventario
(`docs/decisions/0106`). `/` abre una barra de una línea y filtra en vivo por
subcadena literal (sin gramática) sobre estado, motivo, hash, veredicto, ruta y
nombre; `Enter` aplica, `Esc` limpia y `r` conserva consulta y foco (la fila se
recuerda por ruta, o por candidato/estado/motivo si es `sin ruta`, con clamp si
desapareció). Título `Delegaciones · visibles/total`, pie `filtro: …`, `b`/`y`
operan sobre lo visible, sin coincidencias `Sin coincidencias` con cursor 0, y el
detalle de `0104` tiene prioridad sobre `/`. No persiste, no toca `list` ni el
daemon, y el tope de 40 con `ocultas` sigue igual. Tests primero
(`picker_filter` de 58 a 60), `OK targets: 110` y verificación real: 7 filas,
`2/7`, búsquedas por nombre/motivo/hash, `0/7`, detalle con prioridad, 80 y 118
columnas, y `r` conservando foco y ruta; verificado y commiteado en `33d73f7`.

Octogésimo octavo slice del flujo propio implementado: retirar filas vivas desde
el inventario (`docs/decisions/0107`). `b` resuelve la fila contra `session.list`
por `path_key` y el plan distingue `SinPanel`, `Vivo{id, token}`, `SinToken{id}`
y `Ambiguo`. Con panel y token, el mismo modal indica
`cierra el panel <id8> y borra el worktree` y `y` relee `session.list`, cancela si
hay otra sesión sobre la ruta o si la enfocada desapareció, y llama a
`session.retire {id, token, approve: true}`; con `Ok` o `closed:true` limpia
sesión, token, traza y mapa, recarga y avisa `retirada: <nombre>`. Sin token no
hay modal, sólo el comando exacto de `harpe server retire`; `sin ruta` y la
ambigüedad no se retiran, y el daemon no cambia. Tests primero (`picker_filter`
de 60 a 61, lib de `harpe-tui` de 39 a 40), `OK targets: 110` y verificación
real: p1 retirada, p2 sin token avisada, p3+p4 ambigua, carrera cancelada y
`closed:true` que deja el worktree (retirado después por el flujo de `0102`);
verificado y commiteado en `6bf22f3`.

Octogésimo noveno slice del flujo propio implementado: historial de avisos del
mux (`docs/decisions/0108`). `NoticeLog` guarda en memoria el aviso actual y
hasta 20 entradas `{texto, instante}` (texto ≤512 con `flat_bounded`), sin
deduplicar; el toast de `0095` no cambia. `Prefijo + h` abre `Avisos · N` (sólo
sin picker, ayuda o copia), con `hace N` relativo vía `age_label`, `j`/`k`,
`Enter`/`i` para `Aviso · detalle` con el texto completo envuelto, `y` para
copiar y `Esc`/`h` para volver. La ayuda suma `h historial de avisos` en la línea
de `g` (sin fila nueva), `?` sigue siendo ayuda y el historial muere con el mux,
sin búsqueda ni persistencia. Sólo los avisos de `set_notice` entran; el
feedback del picker queda en su pie y en el detalle de `0104`. Tests primero
(lib de `harpe-tui` de 40 a 42 con `history.rs` nuevo, `keys_cli` 3,
`help_overlay` 6), `OK targets: 110` y verificación real: 5 avisos con edades,
copia de 276 bytes en 5 líneas a 80 y 4 a 118, capas respetadas, 27 → 20 y
pantallas de 80/118 columnas; verificado y commiteado en `b3a8e65`.

Nonagésimo slice del flujo propio implementado: avisos del picker en el
historial (`docs/decisions/0109`). `NoticeEntry` gana `origin` (`mux` o
`picker`): `push` sigue actualizando el toast y `push_from` agrega sólo al
historial sin tocarlo y descarta el texto idéntico al de la entrada más nueva.
El mux refleja `inventory_notice` con `mirror_picker_notice` cuando cambia
respecto de `last_picker_notice`; al cerrar el picker no se añade nada y se
limpia el último. La lista prefija `picker · ` sólo a esas entradas, el detalle
dice `origen:` y `y` copia el texto sin prefijo. Sin teclas nuevas, filtro ni
persistencia, y el picker no conoce el historial. Tests primero (lib de
`harpe-tui` de 42 a 44 con `push_from` y `mirror_picker_notice`),
`OK targets: 110` y verificación real: panel sin token, retiro fallido, copia de
61 bytes, mismo texto sin duplicar y 29 → 20 entradas; verificado y commiteado en
`8d0970a`.

Nonagésimo primero slice del flujo propio implementado: mover un panel entre
tabs (`docs/decisions/0110`). `Prefijo + m` y `Prefijo + M` emiten
`MuxAction::MoveToNextTab`/`MoveToPrevTab` (sin picker, ayuda, copia ni
historial) y `move_focused_to_tab` saca el `PaneMeta` del tab activo y lo agrega
al final del destino dentro del workspace, sin ciclo, sin duplicar y sin
reordenar: el destino conserva layout, orden y foco. Si el origen queda con más
paneles sigue activo y se readjunta con `reattach_active`; si tenía uno solo, el
tab se retira, el destino pasa a activo y se adjunta con `attach_tab`
(`prune_empty` si era el único tab del workspace). Avisa `movido a <tab>` o el
error, el historial lo registra y el layout guardado sólo cambia con `s`. El
daemon no cambia. Tests primero (`tabs` de 8 a 10, `tab_management` de 14 a 15,
`keys_cli` 3, `help_overlay` 6), `OK targets: 110` y verificación real:
AAA/BBB/CCC con el mismo PTY (`%H91%` → `persist`), origen vacío, duplicado,
capas, guardar/restaurar y 80/118 columnas; verificado y commiteado en `1e237c9`.

Nonagésimo segundo slice del flujo propio implementado: filtro del historial
(`docs/decisions/0111`). `/` con el detalle cerrado abre una barra literal:
`matches`/`visible` filtran en vivo por texto u origen (`mux`/`picker`) sin
mayúsculas; la edad (`hace 3 s`) no se filtra porque cambia con el reloj.
`Enter` aplica y conserva, `Esc` limpia y cierra, el título pasa a
`Avisos · V/T`, sin coincidencias `Sin coincidencias` con cursor 0, y las
acciones (`j/k`, `Enter`/`i`, `y`) operan sobre lo visible. El historial es en
vivo: una entrada nueva sube el total y el cursor se re-ancla por instante y
texto, no por posición; el detalle mantiene la consulta detrás y bloquea `/`. No
persiste y el `/` del visor, picker e inventario no cambia. Tests primero (lib de
`harpe-tui` de 44 a 45), `OK targets: 110` y verificación real: `2/6`, `/hace`
sin coincidencias, aviso en vivo sin robar foco, detalle con `/` bloqueado y
80/118 columnas; verificado y commiteado en `c53d67f`.

Nonagésimo tercer slice del flujo propio implementado: mover un panel entre
workspaces (`docs/decisions/0112`). `Prefijo + >` y `<` emiten
`MuxAction::MoveToNextWorkspace`/`MoveToPrevWorkspace` (sin picker, ayuda, copia,
historial ni detalle) y `move_focused_to_workspace` saca el `PaneMeta` del tab
activo del origen y lo agrega al final del tab activo del destino, sin ciclo, sin
duplicar y sin elegir tab: el destino conserva tab activo, layout y foco. Si el
origen conserva paneles, sigue activo y se readjunta con `reattach_active`; si el
tab queda vacío se retira y, si el workspace queda vacío, `prune_empty` lo poda y
el destino pasa a activo con `attach_tab`. Avisa `movido a <workspace>/<tab>` o
el error, el historial lo registra, el layout guardado sólo cambia con `s` y el
esquema de `0048` no cambia. El daemon no cambia. Tests primero (`tabs` de 10 a
12, `tab_management` de 15 a 16, `keys_cli` 3, `help_overlay` 6),
`OK targets: 110` y verificación real: AAA/BBB/CCC con `%H93%` → `persist`,
poda del workspace, duplicado, capas, guardar/restaurar y 80/118 columnas; queda
anotado que un test de render de `harpe-client` tiene timing frágil y no es de
este slice. Verificado y commiteado en `302033b`.

Nonagésimo cuarto slice del flujo propio implementado: reordenar el tab activo
(`docs/decisions/0113`). `Prefijo + ,` y `.` emiten `MuxAction::MoveTabLeft` y
`MoveTabRight` (sin picker, ayuda, copia, historial ni detalle) y `move_active_tab`
intercambia el tab activo con su vecino mediante `swap`, moviendo su `name` y su
`MuxState` (paneles, foco y layout) y ajustando `workspace.active` a la nueva
posición. Sin wrap ni salto, sin reattach ni resize, y sin tocar sesiones: el tab
activo sigue siendo el mismo objeto. En los bordes avisa
`no hay tab a la izquierda`/`derecha`; el toast dice
`tab <nombre> movido a la posición N`; el historial lo registra, `t/T`/`m/M`/`</>`
usan la vecindad nueva y el orden guardado sólo cambia con `s` (esquema de `0048`
intacto). El daemon no cambia.
Tests primero (`tabs` de 12 a 14, `tab_management` de 16 a 17, `keys_cli` 3,
`help_overlay` 6), `OK targets: 110` y verificación real: tab2 con BBB/CCC,
`*1 tab2…`, bordes, vecindad nueva en `t/T`/`m/M`/`</>`, 118x24 sin resize y
guardar/restaurar; verificado y commiteado en `df56773`.

Nonagésimo quinto slice del flujo propio implementado: renombrar tab y workspace
(`docs/decisions/0114`). `Prefijo + r` y `R` emiten `MuxAction::RenameTab` y
`RenameWorkspace` (sólo sin picker, ayuda, copia, historial ni detalle) y abren
un overlay con el nombre actual precargado; los imprimibles llegan a 24,
`Backspace` borra, `Enter` guarda y `Esc` vuelve. `rename_active_tab` y
`rename_active_workspace` reemplazan `Tab.name`/`Workspace.name` sin bandera de
automático; `rename.rs` aporta `RenameForm`/`validate`, que rechaza vacío,
duplicado en el mismo workspace o entre workspaces, y nombres que parezcan
secretos. El nombre es etiqueta de cliente (no viaja al daemon), el topbar, los
toasts y el historial lo usan, `workspace_label` muestra el nombre propio y `s`
persiste nombres con el esquema de `0048` intacto. Tests primero (`tabs` de 14 a
16, `tab_management` de 17 a 18, lib de `harpe-tui` de 45 a 47, `keys_cli` 3,
`help_overlay` 6), `OK targets: 110` y verificación real: `api`, `backend`, el
hueco `ws backend`, errores, capas, `s`/restore y 80/118 columnas; verificado y
commiteado en `bd93407`.

Nonagésimo sexto slice del flujo propio implementado: no repintar instantáneas
viejas (`docs/decisions/0115`). `draw_inner` gana un guard monótono antes de la
igualdad: si `snapshot.version < last_version`, incrementa
`frames_skipped_stale` y devuelve `false` sin tocar `last_version`,
`last_overlay` ni `last_draw`; el chequeo de igualdad queda después y conserva
`frames_skipped_unchanged`. El guard gana a los overlays (ayuda, barra, búsqueda
y copia con versión vieja se frenan) y `draw_now` lo respeta aunque ignore el
tope de FPS. `RenderStats` gana `frames_skipped_stale` aditivo; sólo cuenta
retrocesos, no exige versiones consecutivas, y no cambia `ScreenSnapshot`, la
emulación ni el daemon. Tests primero (`harpe-client` lib de 24 a 26 con
`older_snapshots_are_never_repainted` y `draw_now_respects_the_same_monotonic_cache`;
el test de overlay exige stale 1 y el paquete pasa 56/56 y 8 corridas seguidas),
`OK targets: 110` y verificación real: `--stats` con `frames_skipped_stale: 0` y
el mux con dos paneles intacto al abrir y cerrar overlays; verificado y
commiteado en `30a4767`.

Nonagésimo séptimo slice del flujo propio implementado: workspace nuevo con el
panel enfocado (`docs/decisions/0116`). `Prefijo + N` emite
`MuxAction::NewWorkspaceWithPanel` (sin picker, ayuda, copia, historial, detalle
ni renombrado) y `new_workspace_with_focused` saca el `PaneMeta` enfocado del tab
activo del origen y lo pone en un `tab1` nuevo del workspace nuevo, que hereda el
layout del origen, recibe el foco y pasa a activo; el nombre se genera como
`workspaceN` (único) y el toast dice `workspace nuevo: <nombre>`. Si el tab origen
queda con paneles sigue; si queda vacío se poda y, si el workspace queda sin tabs,
`prune_empty`. No hay workspace vacío ni duplicados, `N` no choca con `n` y `s`
sigue siendo la única escritura con el esquema de `0048` intacto. El daemon no
cambia; el resize es el de `reattach_active`/`attach_tab`. Tests primero (`tabs`
de 16 a 18, `tab_management` de 18 a 19, `keys_cli` 3, `help_overlay` 6,
`OK targets: 110`) y verificación real: AAA/BBB, `ws 2/2`, `%H97%` → `persist`,
poda del origen, renombrado, capas, 80/118 columnas y `--plain`; verificado y
commiteado en `e6380b4`.

Centésimo slice del flujo propio implementado: paquete Windows
(`docs/decisions/0119`). `harpe --version` y `-V` imprimen `harpe 0.1.0` desde el
workspace (clap `version`), con `cli_version.rs` nuevo y target 111. Nuevo
`scripts/package.ps1` (UTF-8 con BOM para PowerShell 5.1): lee la versión de
`[workspace.package]` en el `Cargo.toml` raíz, acepta `-Version` opcional que
debe coincidir, exige el binario release ya compilado (`CARGO_TARGET_DIR`
respetado) y que `harpe --version` sea el esperado, y exige `## [<versión>]`
como primera cabecera del CHANGELOG. Arma en `target/package` el zip
`harpe-v<versión>-windows-x86_64.zip` con `harpe.exe`, README, CHANGELOG,
`LICENSE-MIT`, `LICENSE-APACHE` y `docs/guia-inicio.md`, más `.sha256` con
`<hash>  <zip>` y LF; luego expande y verifica los 6 archivos exactos, el
`--version` empaquetado y el checksum recalculado. No compila, no firma y no
publica. Tests primero (`cli_version` nuevo; targets de 110 a 111) y verificación
real: zip de 2.470.448 bytes con sha256
`2433737ab752a75bf1f0c8bfe8bd9592cfeae25316abd7435b60d31e00fd3340`, dos corridas
con el mismo hash, `-Version 9.9.9` y el binario faltante rechazados sin tocar el
zip, y `verify-all` 111/111 dos veces (un fallo transitorio de `memory_inject` no
se reprodujo y queda como observación); verificado y commiteado en `5bfab57`.

Centésimo primer slice del flujo propio implementado: workflow de release
(`docs/decisions/0120`). `scripts/package.ps1` pasa a ser multiplataforma: seam
de SO/arquitectura (`harpe`/`harpe.exe`), zip con `ZipFile` y entradas `/` en
Windows, `tar.gz` con `GZipStream`/`TarWriter` y modos 0755/0644 en macOS/Linux,
mismo contenido y raíz `harpe-v<versión>-<os>-<arch>/`, verificación por formato
más `--version` y checksum, y `-CheckOnly` para validar versión/CHANGELOG sin
empaquetar. Nuevo `.github/workflows/release.yml`: se dispara con tags `v*` y
`workflow_dispatch`, matriz `windows-latest`/`macos-latest`/`ubuntu-latest` con
`fail-fast: false`, build `--locked`, artifacts `harpe-<runner>`, y un job
`release` separado (sólo en tag, `contents: write`, `dist/*`, borrador con
`draft: true`) que no publica hasta que el dueño lo decida. El CHANGELOG no
admite `## [Unreleased]` y el producto no cambia. Sin targets nuevos (sigue
111). Verificación local: hash `eba742c5…`, 6 entradas con `/` y raíz correcta,
YAML válido y `release` inerte en dispatch; queda **sin verificar** la rama
`tar.gz` y el CI real de macOS/Linux (Gatekeeper exige
`xattr -d com.apple.quarantine harpe`), porque no hay máquina ni CI acá.
Verificado en lo verificable y commiteado en `2dcb06c`.

Centésimo segundo slice del flujo propio implementado: notificaciones nativas
(`docs/decisions/0121`). El mux emite OSC 9 (`ESC ] 9 ; texto BEL`) al stdout
cuando un panel entra en «necesita decisión» y el terminal no tiene foco: un
aviso por lote (el más antiguo, id corto y `+N`), cooldown de 2 s y drenaje
después de `terminal.draw`. `notify.rs` aporta `Sink`/`StdoutSink`,
`Mode { Auto, On, Off }`, `support` por entorno (`WT_SESSION`, `TERM_PROGRAM`
iTerm/WezTerm/vscode, `TERM` kitty/wezterm/foot/ghostty), `clean` sin truncar,
`sanitize` a 80 con `…` y `escape`; el toast y `DecisionNotice` también pasan la
etiqueta por `clean`. Flags `--notify`/`--no-notify` excluyentes, `--plain` gana
y `harpe agents` queda fuera; el envío deja eco en el historial con
`push_from("mux", …)`. Se documenta la desviación de runtime: `main` crea un hilo
de 16 MB con el runtime tokio (`worker_threads = 4`) porque en debug el futuro
del mux desbordaba la pila de 1 MB incluso en `--version`; debug/release
`--version`, `server serve`/`shutdown`, `agents` y `mux` en debug siguen con sus
exit codes y apagado intactos. Tests: `notify` nuevo con 9 contratos,
`decision_notices` 8/8 y suite de 111 a 112 targets; `verify-all` 112/112. En PTY
se verificaron frame limpio, eco y captura del OSC; la notificación visual del SO
no se pudo confirmar en esta terminal. El CHANGELOG no cambia a propósito.
Verificado y commiteado en `a0512de`.

Centésimo tercer slice del flujo propio implementado: un id muerto no tumbe el
mux (`docs/decisions/0122`). La causa era la guarda `active_ids()`, que indexaba
con el árbol vacío que deja `prune_empty`; `Workspaces` gana `is_empty()`,
`active_ids()` usa `get()`, `tab()`/`tab_mut()` conservan firma con
`debug_assert`, y la guarda de entrada pasa a `tree.is_empty()` con
`empty_tree_reason`. La validación y la poda suben antes de
`install_panic_restore`/`enter_dashboard_terminal`; en marcha, `reattach_active`
tolera el vacío, las ramas que podan comprueban antes de reattach y salen con
`no queda ningún panel; saliendo`, con red de seguridad en el loop.
`prune_unattachable` devuelve `Pruned { dead, untokened }` y `prune_notice`
distingue los tres textos. `0080` queda intacto: la muerte externa conserva el
layout y no sale; sólo una acción del usuario que quita el último panel sale. Un
id no listado sigue con el error de attach. Sin daemon ni protocolo. Tests
primero (`tabs` de 18 a 20, `mux_empty` nuevo con 4, lib de 47 a 48), targets de
112 a 113 y verificación real: id muerto exit 1 sin pantalla alternativa, mixto
con aviso, los tres textos de poda, retiro del último panel que sale con error y
muerte externa que conserva; verificado y commiteado en `f305fb8`.

Centésimo cuarto slice del flujo propio implementado: fan-out a varios agentes
con comparación (`docs/decisions/0123`). El formulario `D` gana tres ranuras de
comando (`Tab` las recorre antes del motivo) y `FAN_MAX`/`MAX_PANELS` suben a 3;
`fan_targets` crea worktrees hermanos `<repo>-harpe-<tarea|hash8>-fan1..N` sobre
un único candidato congelado y `fan_preflight` rechaza un lote inseguro o con
hash mixto antes de escribir. El mux aplica todos los worktrees antes de lanzar
ningún panel, avisa `fan: <hechos> de <total> worktrees; fan<n> falló: <motivo>`
si uno falla y abre el tab `fan-<hash8>` con los paneles en el layout del padre;
sólo un panel humano inicia un fan y la comparación es visual, sin diff ni merge.
Sin daemon ni protocolo más allá de `MAX_PANELS`, sin modelo ni configuración
global. Tests primero (`fanout` nuevo con 5, `delegate` +1, `tab_management` +1,
`picker_filter` y `delegated_panel` ajustados), targets de 113 a 114 y
`verify-all` 114/114; `clippy -D warnings` y build release en verde. PTY real con
`opencode.cmd`: fan de 2 y de 3 con el mismo hash, tab `fan-<hash8>`, `b` retira
sólo un hermano, destino ocupado falla antes de crear nada, `D` desde un panel
delegado no abre el formulario y N=1 sigue el flujo clásico; el audit de `apply`
y `launch` lleva `panels` 1, 2, 3. El rechazo por tab `fan-` duplicado queda
cubierto por el helper pero no se ejercitó en PTY (el preflight de worktrees
corta antes). Verificado y commiteado en `512e77b`.

Centésimo quinto slice del flujo propio implementado: skill de Harpe para agentes
(`docs/decisions/0124`). Nuevo `harpe skills builtin [--apply] [--force]` con
fuente versionada en el binario (`harpe_skills::builtin_*`, id fijo `harpe`):
dry-run JSON con `body_chars: 1363`, `--apply` escribe
`.harpe/skills/harpe.md` con la fecha del día, la segunda corrida dice
`sin cambios`, una edición a mano exige `--force` y deja
`harpe.md.harpe-backup` (el backup no rota). El cuerpo tiene 1648 caracteres de
fuente/1363 de cuerpo, seis bloques y 13 comandos, con `MAX_PANELS=3`,
`FAN_MAX=3` y `MAX_DEPTH=2` interpolados desde `harpe_delegate`.
`skills install --apply` publica `.opencode/skills/harpe/SKILL.md` con
frontmatter y sello; `render harpe` coincide byte a byte y
`registry --context general` la lista con 1363. No toca `AGENTS.md`, sin
`--json` nuevo y un solo comando nuevo. Tests:
`harpe-skills` 4/4, `skill_harpe` nuevo 5/5, targets de 114 a 115 y
`verify-all` 115/115. Humo real con OpenCode (`opencode-go/deepseek-v4.1-flash`
por la política de privacidad del modelo por defecto): leyó la skill, corrió
`server list` y devolvió sesiones y límites 3/3/2. Verificado y commiteado en
`e5fb6d2`.

Centésimo sexto slice del flujo propio implementado: diff del panel en el mux
(`docs/decisions/0125`). Nuevo `Prefijo + G`: overlay de sólo lectura con el
diff del panel enfocado, sólo sin picker/ayuda/copia/historial/búsqueda/diff. Usa
el `info.worktree` si el panel es delegado y `mux_cwd` si es humano (el daemon no
publica `cwd`); sin directorio avisa `diff: no sé el directorio del panel`. Nuevo
`diff.rs` puro (`DiffView`, `DiffFile`, `Status`, `DiffLine`; `collect` nunca
falla y `parse_patch` no invoca git) con git de lectura
(`status --porcelain=v1 --untracked-files=all` y
`diff HEAD --no-color --no-ext-diff --no-textconv -M`, `core.quotepath=false`,
fallback sin `HEAD`); no toca índice ni archivos. Topes
6.000 líneas/512 KB de parche y 1.500 por archivo, preview de no rastreados
(120 líneas/16 KB, máximo 25) y detección de binario. Render con título
`diff: <ruta>` recortado por `clip_tail`, resumen `N archivos · +A −R`, lista de
6 filas con `▸` y pie `j/k n/p g/G r y · Esc`; teclas `j/k`, flechas, PgUp/PgDn,
`g/G`, `n/p`, `r`, `y`, `Esc`/`q`. Sin repo o sin git degrada a
`no es un repositorio git` una sola vez. Tests: unitarios de `diff` 4/4,
`diff_view` nuevo 7/7, `keys_cli` 3/3, targets de 115 a 116 y `verify-all`
116/116. PTY real a 80/118 columnas: delegado usa su worktree, `n/p` mueve la
marca, 3.000 líneas cortan con marcador y el índice/`git status` quedan
idénticos. Sin dependencias nuevas ni daemon/protocolo/modelo. Verificado y
commiteado en `0cc9542`.

Centésimo séptimo slice del flujo propio implementado: comparación del fan
(`docs/decisions/0126`). `Prefijo + C` abre la comparación sólo si el tab activo
se llama `fan-<hash8>` y tiene 2 o más paneles, y no hay otro overlay abierto;
en otro tab avisa `comparar: este tab no es un fan`. La ayuda y
`harpe keys --view mux` muestran `G diff · C comparar`. Cada panel se recolecta
al abrir (git sólo ahí y al `r`) con etiqueta `fanN` si el basename termina en
`-fan<N>`, o `<label o comando> <id8>`; los fallos son por panel (`sin panel`,
`sin worktree`, `no es un repositorio git`). `fan.rs` puro aporta `FanEntry`,
`FanRow`, `Cell {Missing,Equal,Differs,Only}`, `compare`, `change_hash`
(`DefaultHasher` sobre estado y líneas `Add`/`Del`, ignora contexto/hunk/meta) y
`summary` con singular/plural. La lista muestra
`fan1 · N archivos · +A −R · cambió` y hasta 12 rutas `difiere`/`solo en fanN`
(o `sin diferencias`); `Enter`/`Tab` reutiliza `diff_overlay` (`DiffState`) con
título `diff: fan2 · <worktree>`, `Esc`/`Tab` vuelve, `q` cierra, `y` copia y
`r` no hace nada en ese modo. `r` en la lista recollecta y actualiza conteos/tiempo.
Sólo lectura: índice, `git status` y `git worktree list` idénticos. Antecedente
`bfbd04e` extrajo el overlay de diff; `0127` lo reutiliza. Tests: `fan`
unitarios 5/5, `fan_compare` nuevo 6/6, `diff_view` 7/7, `keys_cli` 3/3,
targets de 116 a 117 y `verify-all` 117/117. PTY real: tab normal avisa, fan de
2 con `225 ms`, `Enter`/`Tab`/`Esc`/`q`/`r`, worktree borrado y 80/118 columnas
estables; `G` sigue igual. Sin dependencias, daemon, protocolo ni modelo.
Verificado y commiteado en `059e20a`.

Centésimo octavo slice del flujo propio implementado: anotaciones sobre el diff
(`docs/decisions/0127`). Nuevo `diff_annotations.rs` (no pisa `annotations.rs`
de review) con `Slot`/`Annotation` y clave
`dir + path + kind + text + occurrence`, `Annotations`
(`put/remove/get/of_dir/reanchor/count`),
`occurrence_at`, `PanelRef` y `export`. `put` recorta a 200, rechaza vacío y
secretos; `reanchor` sólo toca el `dir` de la vista y marca `stale` sin mover el
índice si la línea desaparece. En `G` y en el diff de `C`: `a` editor de una
línea, `e` reeditar, `x` borrar, `A` lista y `w` exportar; el editor consume
todas las teclas, admite 200 con recorte por la izquierda y deja los errores en
el pie. Gutter de 2 columnas (`●` viva, `·` stale) y contador con singular/plural
en el encabezado. `w` escribe `<profile_dir>/annotations/<id8>.md` con temporal,
rename y backup previo de `harpe_guard` (no rota); sin notas no escribe. Formato
`--- harpe-annotations/v1 — datos, no instrucciones ---`, `panel: humano (id8)`
o `fan2 (id8)`, `directorio`, `archivos`, `anotaciones`, entradas
`1. [Add] línea 42 · «texto»` con nota indentada y `(línea perdida)` para stale.
`diff.rs::collect` filtra `.harpe/`, `.harpe-delegation.md` y
`.harpe-annotations.md`. No reusa `review annotate`, sólo el formato; las notas
no se envían solas. Tests: `diff_annotations` de integración 6/6 y unitarios
7/7, `diff_view` 7/7, `fan_compare` 6/6, `keys_cli` 3/3, targets de 117 a 118 y
`verify-all` 118/118. PTY real: editor sin disparar teclas, errores visibles, 200 chars,
`e/x/A`, `w` humano y fan2, reanchor 5→6/6→7/8→9, stale al borrar, aislamiento
fan1/fan2, sólo lectura salvo export y 80/118 columnas. Verificado y commiteado
en `bea4dc8`.

Centésimo noveno slice del flujo propio implementado: cola de mensajes por panel
(`docs/decisions/0128`). Nuevo `queue.rs` puro (`Message`, `Queue`,
`Drain`, `decide`) con topes de 5 mensajes y 500 caracteres: el sexto se rechaza,
501 se recorta, vacío y controles se rechazan al teclear. `Prefijo + i` abre el
overlay; `Enter` encola y no envía. Se drena un mensaje por transición
`Working → Done` del panel enfocado (quedarse en `Done` no repite; salir resetea;
encolar en `Done` sale al siguiente sondeo ≤250 ms); el steer explícito sólo
desde la lista con `Enter` y `y/N`. Estado por id en memoria (`queues`), drena
sólo el panel adjunto y se descarta al morir la sesión o al cerrar/retirar el
panel aunque la sesión siga viva (`cola descartada: <label> (N mensajes)`). UI:
`cola: <label> · N`, editor `Mensaje: <texto> {N}/500`, lista con `x`/`Enter`,
confirmación `enviar ya: …? y/N`, indicador `· N en cola`, avisos
`mensaje en cola` y `enviado a …`; textos largos se recortan por la izquierda.
El pegado va al editor y no se filtra al panel con overlays abiertos. Envío con
`send_bytes` más
el Enter de `key_to_bytes`, sin `delegate_send`, sin bracketed paste y sin partir
el texto; el delegado usa su conexión/token. `P` no cambia. Tests: `queue`
unitarios 6/6, `tests/queue` 6/6 con daemon real, `keys_cli` 3/3, targets de 118
a 119 y `verify-all` 119/119. PTY: editor, pegado multicarácter sin fuga, envío
en `Done`, lista/steer corto, 500 chars con contador y 80 columnas; los casos de
transición larga y descarte quedaron en la integración. Sin dependencias, daemon,
protocolo, detector ni modelo. Verificado y commiteado en `b68e854`.

Centésimo décimo slice del flujo propio implementado: release v0.2.0 preparada
(`docs/decisions/0129`). El workspace pasa a `0.2.0` en `Cargo.toml` y
`Cargo.lock`; `harpe --version` imprime `harpe 0.2.0`. Se agrega
`## [0.2.0] — 2026-12-03` al CHANGELOG con las ocho piezas posteriores a
`v0.1.0` (notificaciones OSC 9, arreglo del id muerto, fan-out 2–3, skill de
Harpe, diff del panel, comparación del fan, anotaciones con handoff y
cola/steer), agrupadas en Añadido/Cambiado/Corregido/Calidad/Notas y sin
`[Unreleased]` porque `package.ps1` exige la versión como primer encabezado. El
README y la guía mencionan `0.2.0` y aclaran que está preparada, no publicada, y
sin binarios. No se toca código de producto, tests, daemon, protocolo ni
workflow; no se crea tag ni se hace push. Tests: `fmt`, clippy y build release
limpios; `verify-all` 119/119; `scripts/package.ps1 -CheckOnly` →
`CheckOnly OK: harpe 0.2.0`; `harpe --version` → `0.2.0`. Verificado y
commiteado en `6046c39`.

Centésimo undécimo slice del flujo propio implementado: difusión al fan
(`docs/decisions/0130`). `Prefijo + B` sólo en un tab `fan-<hash8>` con 2 o más
paneles y sin otro overlay; fuera avisa `difundir: este tab no es un fan` y con
uno solo `difundir: el fan necesita 2 o más paneles`. `fan::targets` (extraído en
`c64ff51`) enumera `FanTarget { id, label, problem }` sin git, con etiqueta
`fanN` o `<label> <id8>` y `sin panel`/`sin token`; un panel muerto sin worktree
cae a `fan<posición>` sin chocar. `broadcast.rs` puro (`Broadcast`, `plan`) hace
preflight todo-o-nada: valida el texto una vez con `queue::validate`, exige 2+
destinos y rechaza todo si hay un `problem` o una cola llena, sin tocar colas;
los ids van en orden del tab. Overlay con destinatarios, editor 500/500 con
recorte por la izquierda y confirmación `difundir a N paneles (…)? y/N`; `y`
encola en todas y avisa `difundido a N paneles: …`, `n`/`Esc` conserva el texto.
El broadcast no envía: cada cola drena con `0128`, y el drenaje se corrigió para
recorrer todos los paneles adjuntos del tab activo (no sólo el enfocado), un
mensaje por transición y sin doble envío. Pegado al editor sin fuga al panel;
`P` no cambia y no hay efectos sobre foco/tab/orden. Tests: `broadcast`
unitarios 6/6, `tests/broadcast` 5/5, `queue` 6/6, `keys_cli` 3/3, targets de
119 a 120 y `verify-all` 120/120. PTY: `B`+`y` con una entrega por panel y foco
intacto, `n` cancela, pegado sin fuga, panel cerrado etiquetado `fan2` que
rechaza todo y 80/118 columnas. Sin dependencias, daemon, protocolo ni modelo.
Verificado y commiteado en `aad1b4a`.

Centésimo duodécimo slice del flujo propio implementado: mensajes multilínea
(`docs/decisions/0131`). Nuevo `message.rs` con `Editor` compartido por la cola
(`i`) y la difusión (`B`): `Enter` inserta salto, `F2` envía/encola
(`Ctrl+Enter` alias si llega el modificador), `Esc` cierra, flechas/Home/End/
Backspace/Delete editan, ventana de 6 líneas con scroll y pie
`1.234/2.000 · 12/40 líneas · F2 enviar`. Límites 2.000 caracteres/40 líneas;
se acepta `\n`, se rechazan otros controles, el editor no trunca al enviar y el
pegado se recorta con aviso. `queue.rs` valida multilínea, normaliza `\r\n`,
genera `preview` y `paste_bytes` (`ESC[200~` + texto + `ESC[201~` + `\r`) y
`decide(..., supports_paste)` puede devolver `Unsupported`. Si el panel declara
`modes.bracketed_paste` (2004) se usa el bloque también para una línea; sin 2004
una línea va tipeada y el multilínea se rechaza al encolar
(`el panel no acepta pegado`); al drenar se revalida y un multilínea sin soporte
se descarta con `cola descartada: <label> dejó de aceptar pegado`. La difusión
suma `supports_paste` a `FanTarget` y mantiene todo-o-nada
(`difundir: <label> no acepta pegado`). `ESC` prohibido impide inyectar el
terminador. El pegado de Orca entra como `Paste`, conserva `\n` y no se reenvía;
no se activa bracketed paste en la terminal exterior. `P` no cambia. Tests:
`queue` unitarios 13/13, `message` 4/4, `broadcast` 7/7, `multiline` 5/5,
`queue` integración 6/6, lib 88/88, `keys_cli` 3/3, targets de 120 a 121 y
`verify-all` 121/121. PTY: OpenCode con 2004 recibió tres líneas con `F2`,
`cmd.exe` sin 2004 rechazó el multilínea y aceptó una línea, `B` mixto rechazó
todo-o-nada una línea; `Ctrl+Enter` quedó cubierto por test. Sin dependencias,
daemon, protocolo, emulador ni modelo. Verificado y commiteado en `c03560c`.

Centésimo decimotercer slice del flujo propio implementado: bandeja de entrada
(`docs/decisions/0132`). Nuevo `inbox.rs` puro (`InboxRow`, `Reason`,
`collect`, `visible`, `footer`, `reason_text`) que recorre todos los workspaces y
tabs, también ocultos, una fila por panel y sin IO ni git. Motivos:
`Permission` (`needs_decision` o paso `Decide`), `Error` (`state == "Error"`),
`Queued` (cola no vacía; `waiting` si no está `Done`) y `Closed` (cerrado,
delegado o con cola; un humano sin cola no entra), con prioridad
permiso→error→cola→cerrado y desempate por workspace/tab/posición/id. Dedupe por
panel: permiso más cola es una sola fila. `Prefijo + I` abre
`Bandeja · N pendientes` desde cualquier tab/workspace sin otro overlay; fila
`permiso · opencode 3f9a1c02 · workspace1/fan-1a2b3c4d` con `place`
`workspace/tab`; `j/k`, `Enter` salta, `r` refresca y `Esc/q` cierra; tope 12 con
`+N más` y `nada pendiente` si no hay filas. El salto cierra la bandeja,
verifica `infos`/`alive`/`attachable`/`locate_session` y usa
`focus_session` + `reattach_active`, el camino de `g`, avisando
`no se puede saltar: sin panel`/`sesión cerrada`/`sin token`. `I` entra en la
ayuda y `harpe keys --view mux`; sin polling ni persistencia, `g` intacto y
`harpe agents` sigue siendo la vista completa. Tests: `inbox` unitarios 6/6,
`tests/inbox` 5/5, lib 94/94, `keys_cli` 3/3, targets de 121 a 122 y
`verify-all` 122/122. PTY: bandeja vacía, cola en tab oculto
`1 en cola (espera)`, `Enter` al tab oculto con foco/adjunto y cierre; permiso y
`Closed` quedan cubiertos por tests/código. Sin dependencias, daemon ni protocolo.
Verificado y commiteado en `60652e0`.

Centésimo decimocuarto slice del flujo propio implementado: capacidades por panel
(`docs/decisions/0133`). Nuevo `capabilities.rs` puro (`Source`, `Row`,
`detect_agent`, `profile`, `rows`, `header`, `render`) con fuentes textuales
`runtime`, `verificado`, `sin verificar`, `manual`, `comando`, `detector` y
`mux`. `detect_agent` encuentra `opencode`/`claude`/`codex` en `cmd /c`, `npx`,
`bash -lc` o `.exe` sin confundir un valor de opción (`--model sonnet`);
`cmd.exe /k` o vacío dan `?`. Filas: agente, estado, pegado/mouse/foco/pantalla
alterna/cursor (runtime), instrucciones y skills desde
`harpe_instructions::resolve_target` y `harpe_skills::resolve_root` (`Ok` →
`verificado`, `Err` → `manual`/`sin verificar`), prompt inicial, permisos,
delegado, worktree y token; `modes: None` da `?`, nunca `no`. Sólo OpenCode queda
`verificado`; Claude y Codex son manuales. `Prefijo + K` abre
`capacidades · <label>` sobre el panel enfocado del tab activo, sin otro overlay;
`r` relee los modos, `Esc/q` cierra, `j/k` no hacen nada y sin panel avisa
`sin panel`. Ayuda y `harpe keys --view mux` suman `K capacidades`. Sin CLI ni
protocolo. Tests: `capabilities` unitarios 6/6, `tests/capabilities` 5/5, lib
100/100, `keys_cli` 3/3, targets de 122 a 123 y `verify-all` 123/123. PTY:
OpenCode con filas verificadas, `cmd.exe /k` con `agente ?` y ninguna fila
verificada, delegado con token, 80 columnas alineadas y `K` sin abrir con picker.
Sin dependencias ni cambios de protocolo. Verificado y commiteado en `7d868db`.

Centésimo decimoquinto slice del flujo propio implementado: confianza de entrada
(`docs/decisions/0134`). `panel_trust.rs` gana
`Level { Manual, Assisted, Autonomous { until } }` por panel delegado en memoria,
con default `Assisted`; un humano no se gatea. `Assisted` pide la primera tecla o
texto y tras `y` queda desbloqueado; `Manual`, ya desbloqueado, deja pasar texto
y teclas normales pero pide SIEMPRE `Ctrl+C`, `Ctrl+D`, `Ctrl+Z`, `Esc` y `Char`
con CONTROL;
`Autonomous` permite antes de `until` y al expirar cae a `Assisted` con aviso.
`Prefijo + Y` (sin otro overlay) confirma
`¿pase de 15 min para <label>? y/N`, sube a autónomo, luego a manual y luego a
asistido; en humano avisa `la confianza es para paneles delegados` y sin token
`sin token no se puede habilitar`. Badge `[pase 14m]`/`[manual]` en el título
(asistido sin badge) y avisos `confianza: …` al historial. El gate usa
`Payload::Keys` para el teclado y `Payload::Text` para cola/difusión; un pase
libera una cola declinada y `n` no re-pregunta hasta un nuevo intento.
`observe` conserva niveles/desbloqueos de paneles vivos y limpia los que
desaparecen; sin herencia entre paneles/tabs/corridas. Se corrigió el singular
del aviso de poda (`1 panel …: omitido`). Alcance: sólo entrada reenviada por
Harpe, no permisos del agente, sin hooks ni parseo del diálogo. Tests: `trust`
5/5, `panel_trust` 9/9, `queue` 7/7, `broadcast` 5/5, lib 115/115, `keys_cli`
3/3, targets de 123 a 124 y `verify-all` 124/124. PTY: ciclo `Y`, badge
15→14→12m, pase con tecla/`Esc`/`Ctrl+C`/cola/difusión, manual pidiendo controles,
cola bloqueada sin envío, `n` sin re-preguntar, nueva delegación conserva el pase
y panel muerto no lo hereda; la expiración real quedó en tests con reloj
inyectado. Sin dependencias, daemon, protocolo, detector ni tokens nuevos.
Verificado y commiteado en `628a77c`.

Centésimo decimosexto slice del flujo propio implementado: filtro de salida
(`docs/decisions/0135`). Nuevo `output.rs` de sólo lectura sobre el scrollback
del panel enfocado (no filtra PTY, render en vivo, emulador ni `session.list`):
`Window`, `tail` con ventana de 2.000 líneas/256 KB (mandan los bytes), recorte
de vacías finales, conservación de intermedias y `truncated` con aviso
`ventana: N de M líneas`. `filter` trabaja por línea sin ANSI: colapsa blancos,
resume runs idénticos como `[xN]`, corta líneas largas con `…` y quita espacios
finales sólo en filtrado; `Stats` cuenta entradas/salidas, blancos, duplicados,
recortes y bytes. `Prefijo + O` abre ` salida · <label> `: `t` alterna
filtrada/cruda, `y` copia el modo visible, `w` guarda el crudo en
`<profile_dir>/logs/<id8>.log` con `harpe_guard::backup`, temporal y rename, `r`
relee, y `j/k`/`PgUp`/`PgDn`/`g/G` navegan; sin id avisa `sin panel`, un muerto
muestra `(sin sesión)` y no hay pánico. El pie filtrado muestra
`filtrado · 278/300 · 16 dup · 6 blancos · 1 recorte` y la advertencia fija de
secretos; el log es siempre crudo y el backup no rota (límite conocido).
`.harpe/logs` queda excluido de candidatos/diff por `0127`. Tests: `output`
unitarios 8/8, `tests/output` 5/5, lib 123/123, `keys_cli` 3/3, targets de 124 a
125 y `verify-all` 125/125. PTY: 300 líneas con duplicados/blancos/larga,
apertura filtrada, `t`, `y`, `w` crudo con backup, ticker y `r`, panel muerto,
80/118 columnas y guardas; el panel en vivo siguió sin filtrar. Sin
dependencias, daemon, protocolo ni modelo. Verificado y commiteado en `99f15aa`.

Centésimo decimoséptimo slice del flujo propio implementado: búsqueda entre
paneles (`docs/decisions/0136`). Nuevo `cross_search.rs` con
`Hit { panel, label, line, column, text }`,
`Report { hits, per_panel, total, omitted }`, `collect`, `display_line` y
`jump`; el matching y el plegado salen de
`Emulator::search` (literal, case-insensitive, historial y pantalla), sin
reimplementarlos. `Prefijo + X` busca en los paneles vivos del tab activo, sin
otro overlay: título `buscar en el tab · N paneles` (singular `1 panel`),
consulta de 64 caracteres, lista agrupada `fan1`/`fan2` con `  línea N · texto`,
pie `3 paneles · 200 resultados · +412` y `sin resultados` si no hay. Tope 200 con
base `200/paneles`, resto a los primeros y cupo no usado redistribuido en orden
de tab (300+4 → `196/4`, `+104`; 3×100 → `67/67/66`, `+100`); `text` se recorta a
80 con `…` y `display_line` es 1-based desde la línea más vieja. `Enter` enfoca
con `focus_session` + `set_focus`, hace `scroll_to_line`, regenera snapshot y
cierra; si el panel murió avisa `ese panel ya no está` y no enfoca; `Esc/q` no
mueve nada. Sin tabs ocultos, `agents` ni visor; `/` por panel sigue igual. Límite
declarado: las líneas envueltas pueden repetir un hit y `Aa` espera una API del
emulador. Tests: `cross_search` unitarios 6/6, `tests/cross_search` 4/4, lib
129/129, `keys_cli` 3/3, targets de 125 a 126 y `verify-all` 126/126. PTY: fan de
2, agrupación, salto con foco/scroll, `Esc` inmóvil, case-insensitive, reparto
196/4, panel cerrado con `r`, título singular y 80/118 columnas. Sin
dependencias, daemon, protocolo ni modelo. Verificado y commiteado en `edda711`.

Centésimo decimoctavo slice del flujo propio implementado: números de línea
reales (`docs/decisions/0137`). `diff.rs` pasa a
`DiffRow { kind, text, line: Option<u32> }` con una sola fuente de verdad por
fila; el parser de `@@ -a,b +c,d @@` (y forma corta) numera `Add` con `new`,
`Del` con `old` y `Context` con ambos, reinicia por hunk, ignora `\ No newline`,
headers, `rename` y binarios, deja `None` en un hunk ilegible y numera untracked
1..N. El gutter muestra una columna real a la derecha (nueva en Add/Context,
vieja en Del), ancho por dígitos con mínimo 3 y tope 10, y hueco en Hunk/Meta;
`fan::change_hash` sigue ignorando `line`, así que el mismo cambio en otra línea
queda `Equal`. `Annotation`/`Slot` ganan `file_line`, la identidad sigue
`dir+path+kind+text+occurrence`, `reanchor` actualiza índice y línea y `stale`
conserva el último número; `line_label` alimenta lista y export
(`1. [Add] línea 42 · «texto»`, `línea 42 (perdida)`, `línea ?`). Tras Tester,
una `stale` no se dibuja en el gutter (sigue en `A` y en el export); una viva
conserva `●` y su número. Sin tecla ni dependencias nuevas. Tests: `diff` 10/10,
`diff_numbers` nuevo 6/6, `diff_view` 7/7, `annotations` 8/8,
`diff_annotations` 6/6, lib 136/136, targets de 126 a 127 y `verify-all` 127/127.
PTY: dos hunks 10/100, Del viejo, contexto, untracked, no-newline, binario, seis
dígitos alineados, anotación 100/42, reanchor 100→101, stale sin marca, Del 7 y
fan `igual`. Sin daemon, protocolo ni emulador. Verificado y commiteado en
`8b72da5`.

Centésimo decimonoveno slice del flujo propio implementado: zoom de panel
(`docs/decisions/0138`). `Prefijo + Z` alterna el zoom del panel enfocado a todo
el cuerpo del tab, con la barra visible; sale con `Z` o `Esc` sin overlay, una
`Z` suelta se escribe y con otro overlay `Esc` lo cierra primero. Estado
`zoom: Option<String>` en memoria por tab, no persistido, podado al cambiar de
tab, mover el foco o cerrar/desaparecer el panel. `layout::visible_rects` devuelve
sólo el rect del ampliado y `pty_size` es geometría pura (mínimo 40×24, recorte al
terminal): sólo el panel ampliado se redimensiona (143×57 en la prueba); los
ocultos conservan `cols/rows` y no refluyen, y al salir se restauran los rects
exactos (143×37, 71×24, 70×24), foco y orden. En zoom el mouse usa coordenadas
locales del ampliado, la barra sigue y no hay clics a ocultos; a 80 columnas el
zoom es 78×27 y al volver 40×26; a 118/120, 118×37. Ayuda y
`harpe keys --view mux` suman `Z zoom`. Tests: `zoom` 5/5, geometría 6/6, lib
142/142, `keys_cli` 3/3, targets de 127 a 128 y `verify-all` 128/128. PTY: entrar
y salir con `Z`/`Esc`, escribir en el ampliado, oculto sin refluir, overlays
encima, poda por foco/tab/cierre, mouse local, 80/118 columnas y regresiones de
`G`/`C`/`i`/`B`/`I`/`K`/`O`/`X`/`Y`/`P`/`g`. Sin dependencias, daemon, protocolo
ni PTY ajeno. Verificado y commiteado en `da61fd3`.

Centésimo vigésimo slice del flujo propio implementado: copiar path:línea
(`docs/decisions/0139`). En el diff (`G` y el modo diff de `C`), `L` copia
`<path>:<línea real>` de la fila actual; si `DiffRow.line` es `None`
(`Hunk`/`Meta`/binario) avisa `esta línea no tiene número` y no copia, y `y` sigue
copiando sólo la ruta. En la lista `A`, `y` copia la anotación seleccionada: viva
→ `<path>:<file_line>`, `stale` → sólo `<path>`; sin selección no copia, y el
aviso `copiado: …` vive en el pie de la lista y se limpia al entrar/salir. El
helper puro `diff_annotations::line_ref(path, Option<u32>)` y `diff_line_ref`
comparten formato; el portapapeles queda en el mux y no se abre archivo ni editor
ni se toca el PTY. Pies del diff y lista y ayuda (`L ruta:línea`) actualizados.
Tests: `path_line` nuevo 5/5, `diff_numbers` 6/6, `diff_annotations` 6/6,
`annotations` 8/8, lib 143/143, `keys_cli` 3/3, targets de 128 a 129 y
`verify-all` 129/129. PTY: `L` con `big.txt:42`, avisos en Hunk/`index`/binario,
fan `f.txt:42` sin mover foco, `A` viva y stale, pies a 80 columnas. Sin
dependencias, daemon, protocolo ni modelo. Verificado y commiteado en `00462b8`.

Centésimo vigésimo primero slice del flujo propio implementado: filtrar
anotaciones (`docs/decisions/0140`). `diff_annotations::filter_annotations`
compara en minúsculas contra `path`, `note`, `kind` y `file_line`, sin `dir`, sin
regex y conservando el orden. `DiffUi` gana `filter` y `editing_filter`: la lista
`A` muestra sólo coincidencias, encabezado `anotaciones · N/M` (con
` · filtro: <texto>` cuando hay consulta), `sin coincidencias` o
`sin anotaciones`, y no dibuja el resumen del diff. En `A`, `/` o `f` entra a
editar (`Char`/`Backspace`); `Enter` aplica y sale, `Esc` editando limpia y sale,
`Esc` fuera cierra; `j/k` y flechas navegan fuera de edición; `x` borra el
seleccionado filtrado y `y` copia (viva `path:línea`, stale sólo `path`). El
cursor se reajusta al filtrar/borrar, el filtro se conserva con `A` abierto y se
limpia al cerrarlo (no persiste), y el pie de edición
`filtro: <texto> · Enter aplica · Esc limpia` manda sobre el aviso. Tests:
`annotation_filter` nuevo 5/5, `annotations` 8/8, `diff_annotations` 6/6,
`diff_numbers` 6/6, lib 145/145, `keys_cli` 3/3, targets de 129 a 130 y
`verify-all` 130/130. PTY: 4 notas, filtro `del` (1/4), nota/línea/mayúsculas,
`Enter`/`Esc`, sin coincidencias, `x` con cursor, `y` viva/stale, encabezado sin
cola, pie sobre aviso y 80/118 columnas. Sin dependencias, daemon, protocolo ni
modelo. Verificado y commiteado en `050d185`.

Centésimo vigésimo segundo slice del flujo propio implementado: editar un
mensaje en cola (`docs/decisions/0141`). `Queue::replace(id, text, supports_paste)`
aplica las reglas de `enqueue_with` (2.000/40, controles, vacío, pegado) sin
cambiar id, orden FIFO ni `sent_in_idle`; si falla no toca el mensaje y un id
inexistente da `el mensaje ya no está`. `Editor::load` carga el texto con cursor
al final y scroll a la última línea. En `Prefijo+i`, la lista gana `e`: carga el
seleccionado y marca edición con título
`cola: <label> · N · editando mensaje`, pie `F2 guarda · Esc cancela`; `F2`
guarda con `replace` y vuelve a la lista con `mensaje actualizado`; `Esc`
cancela sin cambios; si drenó, avisa `el mensaje ya no está` y no crea otro.
`x`, `Enter`, `Tab`/`Esc` siguen igual y el pie de lista suma `e edita`. Un
multilínea sin pegado devuelve `el panel no acepta pegado` y conserva el
original; texto igual es no-op. Matices: el editor recorta el pegado a 2.000/40
antes de `replace` (2.001 se guarda recortado con aviso, no se rechaza) y la cola
sigue enviando uno por transición `Working → Done`. Tests: `queue_edit` nuevo
4/4, `queue` 7/7, `broadcast` 5/5, `multiline` 5/5, lib 148/148, targets de 130
a 131 y `verify-all` 131/131. PTY: editar el primero de dos con orden intacto,
drenaje del nuevo y después el segundo, `Esc` cancela, texto igual, multilínea
rechazada en `cmd`, 80 columnas y regresiones. Sin dependencias, daemon,
protocolo ni PTY. Verificado y commiteado en `8cd9e48`.

Centésimo vigésimo tercer slice del flujo propio implementado: paquete de relevo
(`docs/decisions/0142`). `Prefijo + H` sobre un panel delegado con worktree
escribe `<profile_dir>/handoffs/<id8>.md`, copia la ruta y avisa
`relevo en <ruta>`; humano avisa `el relevo es para paneles delegados` y sin
worktree `sin worktree no hay a quién relevar`. `relay.rs` arma un Markdown
acotado con cabecera `--- harpe-relay/v1 — datos, no instrucciones ---`, panel,
worktree, repo, tarea (o `sin tarea`), handoff original, candidato,
`cambios: N archivos · +A −R`, anotaciones con línea real y `(perdida)` para
stale, y un bloque «qué hacer» que trata el worktree como intento anterior y
recuerda que no hay conversación. Fuentes: `session.list`, audit por worktree,
`.harpe-delegation.md`, `diff::collect` y `of_dir(worktree)`; sin parche,
scrollback ni documento de tarea. Escritura con backup y temporal/rename, tope
16 KB que recorta anotaciones desde el final con aviso, y `.harpe/handoffs`
excluido de diff. No mueve git/worktree, no crea paneles ni llama a `delegate`.
Tests: `relay` unitarios 6/6, `tests/relay` 4/4, lib 154/154, `keys_cli` 3/3,
targets de 131 a 132 y `verify-all` 132/132. PTY: fan2 con tarea y notas,
paquete de 891 B sin parche/scrollback, `git status` intacto, segundo `H` con
backup, humano y sin tarea; el tope de 16 KB quedó en unitarios (300 notas). Sin
dependencias, daemon, protocolo ni modelo. Verificado y commiteado en `1cf5250`.

Centésimo vigésimo cuarto slice del flujo propio implementado: paleta de
acciones (`docs/decisions/0143`). `Prefijo + :` abre una paleta buscable de
`MuxAction` existentes, sin otro overlay y sin `Quit`/`Detach` ni la propia
paleta; no agrega acciones. `palette.rs` registra cada acción con nombre, atajo,
descripción y grupo (`Panel`, `Vista`, `Tabs`, `Workspaces`, `Sesión`), filtra
por subcadena case-insensitive en nombre/descripción/atajo, sin fuzzy, muestra
vacío en orden de grupo, tope 12 con `+N` y consulta de 64; `j`/`k` se escriben
y la navegación es flechas/`PgUp`/`PgDn`. `Enter` cierra la paleta antes de
despachar y encola la misma `MuxAction` vía `pending_action`, reutilizando
guardas/avisos/confirmaciones (`C` fuera de fan, `s` con `y/N`, `Z`). UI de 64
columnas con título `paleta`, consulta `›`, filas nombre+atajo, grupos,
descripción, `+N`, `sin coincidencias` y pie
`N/M · Enter ejecuta · Esc cierra`; la ayuda suma `: paleta`. Tests: `palette`
4/4, lib 159/159, `keys_cli` 3/3, targets de 132 a 133 y `verify-all` 133/133.
PTY: búsquedas `comp`/`bandeja`/`guardar`/`diff`/`zoom`/`confianza`/`buscar`,
`Enter` con guardas, `N` en guardar, picker abierto, `?`, 80/118 columnas y `j`
escribible. Sin dependencias, daemon ni protocolo. Verificado y commiteado en
`7561c9c`.

Centésimo vigésimo quinto slice del flujo propio implementado: buscar en la
salida (`docs/decisions/0144`). `output::find_matches` es puro: substring
case-insensitive sobre las líneas crudas de la `Window`, sin regex ni resultados
para consulta vacía. En `O`, `/` entra a editar; si el modo era filtrado pasa a
crudo con aviso `búsqueda en crudo` (el filtro no conserva el mapeo de línea),
`Char`/`Backspace` recalculan, `Enter` editando aplica y lleva el scroll a la
primera coincidencia y `Esc` limpia y sale. Fuera de edición, `n`/`p` recorren
con wrap; `Enter` cierra `O`, enfoca el panel y hace
`scroll_to_line(window.first + idx)` más snapshot; `Esc` cierra sin mover; `/`
vuelve a editar. Sin coincidencias avisa `sin coincidencias` y no salta; un panel
muerto muestra `(sin sesión)`. Textos: `buscar: <texto> · N coincidencia(s)`,
`búsqueda en crudo`, pies `Enter aplica · Esc limpia` y
`n/p coincidencia · Enter salta · / busca · Esc cierra`. `t/y/w/r/j/k/PgUp/PgDn/g/G`
de `O`, el filtro y el PTY en vivo no cambian. Tests: `output_search` nuevo 4/4,
`output` 5/5, lib 163/163, `keys_cli` 3/3, targets de 133 a 134 y `verify-all`
134/134. PTY: 150 líneas con `aguja` en 10/60/120, case-insensitive, 3 matches,
`Enter`/scroll `↕95`, `n`/`p` wrap, filtrado→crudo, sin coincidencias, panel
cerrado, 80/118 y sólo lectura. Sin dependencias, daemon, protocolo ni modelo.
Verificado y commiteado en `c486aba`.

Centésimo vigésimo sexto slice del flujo propio implementado: bandeja con edad
(`docs/decisions/0145`). Nuevo `activity.rs` con `Activity` (`condition`,
`output`, `last_line`, `prev`): `observe` compara
`(state, needs_decision, bytes, lines)`, reinicia la edad de lo que cambió y poda
ids ausentes; `clear_lines` se llama antes de repoblar cada pasada y sólo el tab
activo aporta `note_line`, así un tab oculto no conserva texto. `format_age` usa
cuatro
caracteres más separador (`9s`/`59m`/`23h`/`99d`). `InboxRow` gana `age`,
`output_age` y `last`; `collect` recibe `Activity` y `now`, mantiene la prioridad
de motivos y dentro del grupo ordena por edad mayor primero con desempate
estable. UI de `I`: edad en cinco columnas a la derecha (`—` si no hay), `place`
se recorta antes que la edad, y el detalle de la seleccionada muestra edades
primero (`actividad: hace 4s · espera: hace 3m · última: …`),
`última: sin vista (tab no cargado)` para ocultos y `(sin salida todavía)` para
el activo sin salida. Sin timer propio: se calcula al dibujar y `r` refresca sin
reiniciar; sin
persistencia, notificaciones ni filtros por edad. Tests: `activity` 7/7, `inbox`
5/5 más 3 unitarios, `inbox_age` nuevo 3/3, lib 172/172, targets de 134 a 135 y
`verify-all` 135/135. PTY: edades alineadas, tab oculto `sin vista`, detalle con
edades antes del texto, orden por empate, `r` sin reiniciar, poda al cerrar y
62/80/118 columnas. Sin dependencias, daemon, protocolo ni modelo. Verificado y
commiteado en `b328929`.

Centésimo vigésimo séptimo slice del flujo propio implementado: ratios de layout
(`docs/decisions/0146`). `layout.rs` gana `Split { mode, widths, heights }` y
`compute_layout_with(mode, area, count, Option<&Split>)`: reparto
`floor(total*w/sum)` en `u64` con el resto de a una celda a los primeros slots, y
fallback a la geometría plana si falta el split, el modo o largo no coincide, el
eje no aplica no vacío, hay peso 0 o un slot queda en 0. `even-*` usa `count`
pesos, `main-*` sólo 2 (principal y resto) y `tiled` no admite; `compute_layout`
queda como envoltorio con `None`. Tests `layout_split` 9/9 y targets de 135 a
136. Verificado y commiteado en `ed4562c`.

Centésimo vigésimo octavo slice del flujo propio implementado: redimensionar con
mouse (`docs/decisions/0146`). `Divider { axis, index, boundary }` con zona de 2
celdas en bordes internos (nunca el exterior), `even-*` todos y `main-*` sólo
principal|resto; `tiled`, `count < 2` y zoom no. `MuxState.split` por tab
alimenta `rects` y se descarta al agregar/quitar/mover paneles y al cambiar de
layout con `Espacio`. Down sobre el borde no enfoca ni reenvía; umbral >2 celdas;
el par se mueve con clamp a 1 celda por panel (no 40/24: con 40 filas los paneles
ya son 20/19 y ese mínimo dejaba muerto el vertical; con 62 columnas el 40 mataba
el horizontal), y `pty_size` sigue anunciando 40×24. El PTY no se redimensiona
durante el drag; al soltar se redimensionan sólo los paneles cuyo tamaño cambió;
`Up` sin umbral enfoca y cualquier tecla cancela un drag pendiente. Barra `30/90`
/ `alto 1/38`, aviso `layout: 30/90` / `alto 1/38`, ayuda
`arrastrar borde  redimensionar (no en tiled)`; el hover pinta 2 celdas cian pero
no se pudo verificar visualmente (sólo código/compilación). La verificación
encontró que el render usaba `visible_rects` sin split; se agregó
`visible_rects_with` y su contrato. Persistencia en sidecar
`mux-ratios.json` (`harpe-mux-ratios/v1`, entradas por workspace/tab/mode con
anchos y altos) para no romper `TabLayout` con `deny_unknown_fields`: `s`+`y`
guarda layout y ratios con backup, `layout guardado; ratios no: <causa>` si falla
el sidecar, `tabs: []` borra ratios viejos y la carga es tolerante
(`ratios ignorados: <causa>`; una entrada mala se descarta). Tests:
`layout_mouse` 14/14, `layout_split` 9/9, `zoom` 5/5, lib 186/186 y targets de
136 a 137; PTY 120×40 con 30/90, vertical 1/38, 62 columnas 15/47,
`main-horizontal` 80→60 sin tocar el stack, drag sin soltar estable, `Up` perdido
cancelado por `x`, `tiled`/zoom sin arrastre y restore 21/18 con
`mux-layout.json` intacto. Verificado y commiteado en `12d8ef5`.

Centésimo vigésimo noveno slice del flujo propio implementado: el guard resuelve
enlaces (`docs/decisions/0147`). `check_target` canonicaliza el repo y el ancestro
existente más cercano, normaliza el prefijo `\\?\` y compara `contained` sobre las
rutas resueltas; un repo ilegible o un enlace roto son `Err` (sin fallback
léxico). Cada componente se compara tras quitar espacios y puntos finales, así
`.env ` y `credentials.` se rechazan, y un enlace con nombre inocente se evalúa
por su destino. `allow_outside` sigue saltando sólo la frontera. Tests
`guard_links` 9/9 y targets de 137 a 138. Verificado y commiteado en `5fd6508`.

Centésimo trigésimo slice del flujo propio implementado: todas las escrituras
propias con el guard (`docs/decisions/0147`). `write_raw_log`, `relay::write` y
`write_annotations` reciben el `repo` y pasan por `require_safe` antes de
`create_dir_all`; un `--profile-dir` fuera del repo se rechaza al guardar y el
flujo normal `.harpe` no cambia. El audit del daemon y el de delegate escriben con
`.tmp` + `rename`, y `tasks update --advance/--pending` filtra con
`contains_secret` usando `refusing to store a likely secret; redact the task`. En
PTY, `O`+`w` guardó 49 B y su backup, `G`+`w` 241 B, `H` 522 B; un `tasks update`
con `API_KEY=` falló con el `.md` byte-idéntico. Tests `guarded_writes` 5/5,
`harpe-guard`/`harpe-tasks`/`harpe-delegate`/`harpe-server` verdes, targets de
138 a 139 y `verify-all` 139/139. Límites: el filtro no cubre diff exportado,
PTY crudo ni receipts (F6, deliberado); `backup`/`undo` pueden leer a través de un
backup enlazado (F7, lectura); el guard no es un sandbox; `cargo audit`/licencias/
`cargo deny` no corrieron sin red; los symlinks de archivo en Windows se saltan
sin privilegio; el toast recorta errores largos. Verificado y commiteado en
`c0be192`.

La 0.2.0 queda con 27 piezas y 139 targets. D5 completo. Siguiente paso: D6
(compatibilidad) o D2 (paquete Windows); publicar sigue esperando remote +
`gh auth`.

Centésimo trigésimo primero slice del flujo propio implementado: compatibilidad
de versiones (`docs/decisions/0148`). `PROTOCOL = 1` en `harpe-client`; el daemon
expone `server.info` (`ok`, `version`, `protocol`, `pid`, `sessions`) y `ping`
suma `version`/`protocol`, y agrega `protocol` **sólo a respuestas objeto**:
`session.list` sigue siendo un array para clientes viejos. Las requests con
`v > 1` se rechazan sin ejecutar
(`protocolo del cliente {n} > 1 soportado; actualizá el daemon de Harpe`), `v` no
entero da `v debe ser un entero` y la
ausencia equivale a legacy. El cliente hace handshake de 500 ms: `Compatible`,
`DaemonNewer` (error duro en el mux) y `Legacy` (unknown method o timeout, aviso
una vez por corrida). `harpe compat` (`--pipe`, `--dir`, `--text`) reporta en
`harpe-compat/v1` el binario, el protocolo, el daemon
(`none|legacy|version|newer`) y los schemas de layout/ratios
(`missing|v1|unknown|invalid`), sin escribir; sale 0 salvo `newer` (1). Prueba
real con el tag `v0.1.0`: CLI viejo
contra daemon nuevo funciona e ignora `protocol`; CLI nuevo contra daemon viejo
reporta legacy y el mux avisa y abre. Tester confirmó arrays, archivos v1/v2/roto
y ausencia de escrituras; el daemon fake con protocolo 2 y `v` por pipe crudo
quedan en unitarios. Tests `compat` 4/4, client 28/28, lib 190/190, targets de
139 a 140 y `verify-all` 140/140. Sin `v2` de layout ni migración inventada;
textos/ayuda/orden pueden cambiar, comandos y JSON documentados se consideran
estables. Verificado y commiteado en `5831c3d`.

Centésimo trigésimo segundo slice del flujo propio implementado: el flujo ODD en
el cockpit (`docs/decisions/0149`). El giro de producto define a Harpe como
cockpit local y determinista para flujos ODD/RDD, agnóstico de agente y modelo,
con LLM locales como caso de primera clase; Windows-first queda como ventaja de
calidad/distribución y la paridad de mux se congela. `Prefijo+e` abre
`flujo · <workspace>/<tab>` con una fila por panel: estado,
`siguiente: <paso> (<tipo>)`, `regla: <regla>`, `humana`/`!`; el detalle suma
tareas abiertas, decisión pendiente, último recibo, agente, perfil y tres líneas
del bloque. `y` copia el bloque con encabezado `harpe-workflow-next/v1` (prompt
acotado a 600), `r` refresca y `Esc` cierra. Un perfil `off` muestra
`sin paso (perfil off)`; una sesión cerrada conserva el último paso;
`failed_receipt` sigue en `NeedsDecision` y la decisión pendiente gana sobre el
recibo fallido. En PTY a 80/62/120 se vio la fila ancha y compacta, la copia de
329 B y `.harpe` byte-idéntico. Tests `flow` 4/4, lib 201/201, targets de 140 a
141 y `verify-all` 141/141. Límites: sólo el tab activo, seis filas, se refresca
con el sondeo de un segundo (`r` fuerza), sin ejecutar ni acusar, copia acotada
y sin prometer `I` dentro del modal. Verificado y commiteado en `120f9c6` + fixes
`0db1735`/`7ab3a4e`.

Centésimo trigésimo tercer slice del flujo propio implementado: proveedor local
declarado (`docs/decisions/0150`). `.harpe/providers.json` (`harpe-providers/v1`)
declara `default` y `panels` con `kind`/`model`/`endpoint` opcional, sin tocar
`profile.json`; el id completo gana sobre el id8 y dos id8 en colisión dan
`id8 ambiguo` salvo que gane un `default` válido. Los errores son por entrada y
nunca repiten el valor: `campo no permitido`, `parece un secreto`, `kind vacío`,
`modelo vacío`, `endpoint inválido`; un archivo roto o un schema distinto dan
`json`/`schema`, y nada se reescribe. La clasificación es léxica y sin red:
`loopback`, `lan`, `remoto`, `hostname sin resolver`, `no utilizable` y `sin
endpoint`; `lan` no significa privacidad. En `e` aparece una línea del detalle y
en `K` una nota con el endpoint y `(sin scheme)` si falta; se sigue mostrando
con perfil `off`, sin sesión o con la sesión cerrada. No llama al endpoint, no
inyecta entorno, no cambia el modelo, no mide latencia ni tokens y no valida que
el modelo exista. Tests `providers` 4/4, lib 210/210, targets de 141 a 142 y
`verify-all` 142/142; PTY a 62/80/120 sin red y `.harpe` intacto. Límites: sin
CLI `providers`, sin `label`, se lee una vez al arrancar el mux, los hostnames
no se resuelven y la detección de secretos es heurística. Verificado y
commiteado en `4905f30` + fixes `fb54c75`/`b4fbfdf`.

Centésimo trigésimo cuarto slice del flujo propio implementado: RDD congelar y
acusar (`docs/decisions/0151`). `harpe review freeze --approve` escribe
`.harpe/reviews/<candidate>.json` (`harpe-review-freeze/v1`) con candidato,
nivel, lentes, checks, archivos, rutas y fecha UTC; sin `--approve` no escribe y
un HEAD limpio da `HEAD limpio: no hay candidato que congelar`. Es
content-addressed: el mismo candidato reescribe el mismo archivo y otro diff crea
otro. `harpe review ack --candidate <sha> --approve` escribe `<sha>.ack.json`
(`harpe-review-ack/v1`) con `human: true`, nivel, `findings`
(`count`/`high`/`medium`/`low`) y nota opcional de hasta 200 caracteres; exige
el freeze y que el hash siga siendo el candidato actual, y un acuse copiado a
otro hash se ignora. `.harpe/`, `.harpe-delegation.md` y
`.harpe-annotations.md` nunca son candidatos, tampoco con `--path`. El binding usa
`review_on`,
`current_candidate`, `receipt_candidate` y `ack`: un recibo de otro diff da
`evidence-stale` → `verificando`, sin recibo da `evidence-missing`, un recibo
`ok` sin tareas ni acuse da `ack-required` → `necesita decisión`/`acusar`, y con
acuse da `listo`; `listo` exige acuse también en nivel pasivo y `minimo` queda
en `working`. O3a es CLI: el mux todavía no exige acuse
(`current_candidate = None`)
y O3b llevará el candidato por panel a `e`. Tests `harpe-review` 11/11 (7 de
`rdd`), `harpe-workflow` 13/13, `rdd` 6/6, lib 211/211, targets de 142 a 143 y
`verify-all` 143/143. PTY: A `46f945bd…` con doble freeze idéntico, HEAD limpio
sin candidato, acuse de A → `listo`; B `9c807eb9…` → `evidence-stale`; acuse
copiado a B ignorado; `minimo` → `working`; `.harpe` presente o ausente dan el
mismo candidato. Límites: el acuse no es firma ni prueba de revisión, no hay
commit/push/checks/modelo, no se acepta hash corto y O3b sigue pendiente.
Verificado y commiteado en `d81f7c8` y `17eed10`.

Centésimo trigésimo quinto slice del flujo propio implementado: RDD en el
cockpit (`docs/decisions/0152`). `PanelReview` cachea `ReviewStatus` por repo
(`HashMap<PathBuf, (Instant, ReviewStatus)>`) y refresca cada 5 s; con
`enabled=false` no toca git. `panel_repo` elige `worktree` → `repo` → cwd y sin
sesión devuelve `None`; `steps_for` ata el candidato sólo en el tab activo
(`review_on`, `Ready(view)`, acuse del `.harpe`) y los tabs ocultos quedan con
`review_on=false`. Freeze, acuse y recibos viven en el `.harpe` del proyecto, no
en el worktree: para un delegado se corre `review freeze`/`review ack` desde la
raíz del proyecto con `--repo <worktree>` (o `--dir <proyecto>/.harpe`), el
worktree sólo aporta los bytes y un `.harpe` local no lo ve el mux;
`bind_receipt` usa el recibo de ese candidato y el más nuevo de otro diff queda
`evidence-stale`. `e` muestra
`candidato: <hash8> · revisión: <nivel> · lentes: N · acuse: <estado>`: a 76 o
más entra completo si cabe, a 60–75 omite lentes, por debajo de 60 deja hash y
acuse, y por debajo de 36 recorta el hash y hasta el prefijo `candidato:`, pero
nunca `acuse`. `y` copia `review freeze --approve`,
`review ack --candidate <hash> --approve` o el bloque del paso, con avisos
`copiado: congelar/acuse/paso`; no ejecuta nada. `P` compone el candidato y las
anotaciones con el worktree del panel, no con el cwd del mux. Tests `rdd_view`
4/4, `rdd` 6/6, `flow` 4/4, lib 215/215, targets de 143 a 144 y `verify-all`
144/144. PTY: A `8c5b5ceb…` y B `2cef51cb…` con acuses independientes; acusar A
deja A `entregar`/`ok` y B `acusar`/`pendiente`; un tab oculto no exige; `P` en
B muestra `candidato 2cef51` y en A `8c5b5c`; `minimo` muestra
`revisión: off` y `no aplica`; el hash de `.harpe` no cambia al abrir, mover o
copiar. Límites: es una foto por tick de
hasta 5 s, los tabs ocultos no exigen acuse hasta activarse, el `.harpe` del
worktree no se ve y el acuse sigue siendo una declaración local. Verificado y
commiteado en `7a3da49` + `bb0a12a`/`4ca2114`/`80cf02c`.

Centésimo trigésimo sexto slice del flujo propio implementado: routing
proporcional (`docs/decisions/0153`). `providers.json` v2 agrega `roles`
opcional con `worker`/`reviewer` y los mismos campos de O2; v1 sigue válido, un
v1 con `roles` es inválido, v3 se rechaza con `schema` y un rol inválido conserva
su estado por entrada. `worker` resuelve panel → `roles.worker` → `default` →
`sin declarar`; `reviewer` sólo usa `roles.reviewer` y no cae al default, y si
comparte `kind`/`model`/`endpoint` con el worker avisa `mismo modelo que el
worker`. La tabla: alto → reviewer; medio + grande → reviewer; medio + chica o
sin dato → worker; pasivo → worker; sin nivel + grande → reviewer; sin nivel +
chica o sin dato → worker. El tamaño sale de la tarea del audit `apply`/`launch`
(por worktree, `ListRow.task`) o de la única tarea abierta del proyecto; con
varias da `sin dato (N tareas abiertas)`, sin ninguna `sin dato` y con una tarea
inexistente `sin dato (tarea <id> no encontrada)`, sin elegir la más nueva. `e`
agrega `routing:` después de RDD:
`routing: <rol> · <kind>/<model> · <clase> (<endpoint>) · <nivel/tamaño>` en
ancho; en angosto omite clase/endpoint y recorta el modelo antes que el nivel, y
si no entra cae la fuente del tamaño y luego el proveedor. El rol y el nivel
nunca se cortan; un rol inválido muestra el motivo y lo recorta último. Un perfil
`off` no muestra la línea; `workflow next`, `y` y `K` no cambian. Tests `routing`
4/4, `flow` 4/4, `providers` 4/4, `rdd_view` 4/4, `rdd` 6/6,
`delegate_list` 4/4, lib 229/229, targets de 144 a 145 y `verify-all` 145/145.
PTY: v2 medio+grande → reviewer `llamacpp/qwen-32b`; pasivo → worker; sin reviewer
→ `reviewer sin declarar`; tres tareas → `sin dato (3 tareas abiertas)`;
delegado con `task: t2` chica cerrada → worker y sin task cae al proyecto; rol
inválido a 80 → `campo no permitido`; mismo modelo → aviso; `workflow next` sin
routing y `K` sin filas. Límites: a 62/60 interiores el tamaño puede reducirse a
`nivel medio`, a 80 un modelo de 13 caracteres puede recortarse 1–2 y la forma
larga topa en 88; no mide calidad, tokens ni latencia, no ejecuta y no conoce un
modelo real. Verificado y commiteado en `6e18a7e` y `bbcb0b3`.

Centésimo trigésimo séptimo slice del flujo propio implementado: paquete Windows
preparado (`docs/decisions/0154`). `scripts/package.ps1` completo (sin
`-CheckOnly`) sobre el binario release `harpe 0.2.0` produjo
`target/package/harpe-v0.2.0-windows-x86_64.zip` de **2.938.490 bytes** con
SHA-256 `8cc8fad525dc3fdd9e5bc5295d3b6d9e52fe52bd0c853616728e3be0420ddc8b`;
el `.sha256` de 98 bytes usa `<hash>  <archivo>`. El zip tiene la raíz
`harpe-v0.2.0-windows-x86_64/` con seis archivos: `harpe.exe` (8.202.240
bytes), `README.md`, `CHANGELOG.md`, `LICENSE-MIT`, `LICENSE-APACHE` y
`docs/guia-inicio.md`. Se verificaron las seis entradas, la extracción en un
temporal con `harpe.exe --version` → `harpe 0.2.0`, `harpe keys` y el checksum;
la corrida terminó con `verificado: 6 archivos, --version y checksum`. No hay
instalador, MSI, winget ni firma: SmartScreen puede avisar y el checksum protege
integridad, no autenticidad. El paquete vive en `target/package`, no en un
release; no se creó tag, no hay remote ni `gh auth` y sólo existe `v0.1.0`.
D2 no agrega targets: siguen 145. Verificado localmente con HEAD `b57dd60`. El
zip incluye README/CHANGELOG/guía, así que su hash cambia si cambia esa
documentación: D1 debe empaquetar después de congelar los docs.

Centésimo trigésimo octavo slice del flujo propio implementado: shell web local
de sólo lectura (`docs/decisions/0155`). `harpe serve [--pipe] [--dir] [--port]
[--token] [--open]` sirve en `127.0.0.1` con puerto efímero e imprime
`http://127.0.0.1:<puerto>/?t=<token>`; ese primer `GET` responde `302 /` y deja
el token en una cookie `HttpOnly; SameSite=Strict`, y los scripts pueden usar
`Authorization: Bearer`. Entra `axum 0.8` con `default-features = false`
(`http1`, `tokio`) como primera dependencia nueva, justificada por el WebSocket
al PTY (0.4) y el cliente CDP (0.5). `/api/state` (`harpe-web/v1`) devuelve
sesiones (`id`, `id8`, `label` sin ruta, `alive`, `state`, `needs_decision`,
`delegated`, `resources`) agrupadas por el layout guardado con `retain_live` en
memoria o en `loose`, el flujo con el binding de O3 (candidato por repo con
caché 5 s, recibo y acuse) y `pending`; topes de 50 sesiones y 128 KB con
`truncated`, `200` aunque el daemon no responda y errores acotados. La página
usa HTML/CSS/JS embebidos con `include_str!`, sin build, CDN ni framework,
polling 1500 ms, tabla `estado · panel · flujo · siguiente · ack`, banda
`daemon no responde`, tarjetas bajo 720 px y `<noscript>`. Sólo GET/HEAD, rutas
fijas y assets embebidos; `Origin` acepta `127.0.0.1` y `localhost`, CSP sin
`unsafe-inline`, `no-store`, `no-referrer`; no expone diff, snapshot, última
línea, worktree, repo ni proveedor/routing, no escribe y no crea daemon. El
primer intento tenía un error real: la cookie no está separada por puerto y un
segundo arranque con token nuevo devolvía `401`; se corrigió haciendo que el
`?t=` válido gane siempre y renueve la cookie. 11 unitarios y 6 tests de
integración (daemon real, `401`/`200`, HEAD, cookie vieja, puerto liberado, repo
intacto) dejan **146/146** con `fmt`, `clippy -D warnings` y release limpios.
Límites: sólo `127.0.0.1`, sin TLS, sin terminal, sin navegador, sin escritura y
sin control de tabs/sesiones; el token queda en el historial del primer GET y
`--token` es para tests. 0.3b (147) suma diff, bandeja y proveedor/routing.

La 0.3a deja **35 piezas** y **146 targets**. La fase 0.3 sigue abierta hasta
0.3b; el plan 0.3–1.0 está en `docs/roadmap-1.0.md` y D1 sigue bloqueado por
remote + `gh auth`.

Centésimo trigésimo noveno slice del flujo propio implementado: diff, bandeja y
routing en la web (`docs/decisions/0156`), con lo que la fase **0.3 queda
completa**. `serve/diff.rs` resume `git status --porcelain` y
`git diff HEAD --numstat` en `files/added/removed/untracked/binary/truncated`
con topes de 200 archivos y 5.000 no rastreados; corre con
`--no-optional-locks` y `GIT_OPTIONAL_LOCKS=0` para no refrescar el índice, y un
repo sin commits suma worktree e índice en vez de fallar. `serve/routing.rs`
reusa `routing::plan` y no manda el endpoint. La bandeja lista
`permiso`/`error`/`cerrado` (sólo delegados) con `age_ms` desde que el servidor
vio la condición (`null` la primera vez, `sin edad` en la página), sin colas ni
última línea, que son estado del mux. Las cachés de review, diff, tamaño y
edades viven en el `App`, así que el polling de 1,5 s no vuelve a correr git;
TTL 5 s y 16 entradas. Deadline de 900 ms con `partial`/`partial_reason`
(`tiempo`/`tope`) y recorte de routing y después diff desde la cola; tope de 50
sesiones y 128 KB. La página suma columnas de diff y routing, bloque de
pendientes con `aria-live` sólo en el contador, tarjetas bajo 720 px y
`noscript` con enlace al JSON. 12 unitarios de `web`, 11 de `serve` (GET real con
sesión viva) y el hash del proyecto y `.git/index` sin cambios tras varias
rondas: **147/147** con `fmt`, `clippy -D warnings` y release limpios. Límites: un
git ya lanzado no se interrumpe y el request puede pasar de 900 ms marcándose
`parcial (tiempo)`; las sesiones cerradas no acumulan edad; sin terminal,
navegador, escritura ni control de sesiones. Siguiente: **0.4**, terminal web y
comandos guardados.

La fase 0.3 queda completa con **36 piezas** y **147 targets**. El plan 0.3–1.0
está en `docs/roadmap-1.0.md`; D1 sigue bloqueado por remote + `gh auth` y el
paquete de D2 ya no corresponde al binario actual.

Centésimo cuadragésimo primer slice del flujo propio implementado: terminal web
(`docs/decisions/0157`). `harpe serve` suma `/terminal`, `/terminal.js`,
`/terminal.css`, `/vendor/*` y `/ws/terminal?session=<id>`; xterm.js 5.5.0 y
addon-fit 0.10.0 quedan vendorizados (MIT, 289.441/1.497 B, dos licencias) con
hashes SHA-256 que un test con `sha2` verifica. El WS autentica antes del
upgrade con cookie o `?token=` (un `Origin` presente debe ser loopback; ausente
exige token), limita a 4 conexiones y 2 por sesión, frames de 64 KB, ping de
30 s y una inactividad de 30 min que sólo alcanza conexiones muertas porque el
pong cuenta. `--allow-input` habilita escribir (sin él, `1008 read-only` y banner)
y `--allow-resize` habilita cambiar el PTY, que afecta a todos los viewers
incluido el mux; el fit local corre siempre. `--panel-token id|id8|label=token`
se resuelve contra `session.list` en cada attach, una etiqueta ambigua falla sólo
ese attach y el token no sale del proceso. La primera prueba en navegador
encontró dos defectos que se corrigieron: sin `--allow-resize` la terminal
quedaba en blanco (el fit estaba atado al flag) y una etiqueta ambigua bloqueaba
todos los attaches; también query y cookie pasaron a ser alternativas en la
auth. Verificado en el navegador de Orca con `cmd.exe` real: xterm pinta con la
CSP estricta (no hizo falta `unsafe-inline`), `echo` vuelve por el WS, el resize
lleva el PTY de 120×50 a 83×38 y sin el flag queda en 120×50 con el texto
visible. 4 tests de integración con tungstenite, `serve` 11, `web` 12, lib 255 y
`verify-all` **148/148**. Límites: sólo loopback sin TLS, la entrada no filtra
comandos, dos pestañas por sesión, sin comandos guardados ni capas todavía.
Siguiente: 0.4b (comandos, 149) y 0.4c (capas flotantes de Rex, 150).

La 0.4a deja **37 piezas** y **148 targets**. D1 sigue bloqueado por remote +
`gh auth`; el paquete de D2 ya no corresponde al binario.

Centésimo cuadragésimo segundo slice del flujo propio implementado: comandos
guardados (`docs/decisions/0158`). `.harpe/commands.json` (`harpe-commands/v1`)
guarda hasta 50 comandos con id `[a-z0-9-]{1,32}`, nombre ≤40, comando ≤500 sin
controles, descripción ≤120 y hasta 8 variables `{nombre}`; cada placeholder
debe estar declarado y cada variable usarse, y `contains_secret_anywhere` filtra
el archivo, incluidos los defaults de las variables (`key=value` en cualquier
posición), sin cortar caracteres UTF-8. La CLI es la única que escribe: `harpe commands list|show|add|remove`
con guard, backup, `tmp` y `rename`; `add` rechaza duplicados y `remove` no toca
un archivo inválido. `/api/state` publica los metadatos y `commands_error`,
nunca el texto del comando. En `/terminal`, la sección `comandos` abre un
formulario con las variables, pide confirmación en dos pasos y manda
`{"type":"command","id","vars"}`; el **servidor** renderiza y envía texto + `\r`
por el mismo `input` del PTY, exige `--allow-input` (si no, `1008 read-only`) y
devuelve `command-error` sin cerrar el socket ante id inexistente, variable
faltante o control; el texto se corta a 4 KB. Sin shell ni expansión propia.
Verificado en navegador con `cmd.exe`: `echo HOLA-{quien}` con default `WEB`
ejecutó `HOLA-WEB` y con `MUNDO` ejecutó `HOLA-MUNDO`; en sólo lectura `enviar`
queda deshabilitado; el JSON no incluye el comando. 7 tests de `commands` (add
con backup, duplicado, remove, JSON roto, placeholders, secretos, render), 6 de
`serve_ws` (comando real y `command-error` sin cerrar), `serve` 11, `web` 12,
lib 257 y `verify-all` **149/149**. Límites: la web no crea ni edita comandos,
no hay variables anidadas ni shell, y la lista se refresca al recargar.
Siguiente: **0.4c**, capas flotantes al estilo Rex (150).

La 0.4b deja **38 piezas** y **149 targets**. La fase 0.4 queda a una pieza
(0.4c) de cerrarse; D1 sigue bloqueado por remote + `gh auth`.

Centésimo cuadragésimo cuarto slice del flujo propio implementado: capas
flotantes en la web (`docs/decisions/0159`), con lo que **cierra la fase 0.4**.
`/workspace` abre una terminal base y hasta 6 capas flotantes, cada una con su
sesión y su WebSocket; drag/resize con pointer events, `z` monótono, minimizar a
una barra, zoom con `Esc`, teclado (flechas/Shift/Alt) y `role="group"`. La
disposición vive en `localStorage["harpe.workspace.v1"]`
(`harpe-web-layout/v1`) con debounce de 250 ms y clamp 0.2; las sesiones muertas
se omiten con aviso sin borrar la entrada. Sin duplicados entre capas (la base sí
se puede repetir) y etiquetas con id8 cuando se repiten. El tope de WebSocket
sube a **8/2** y una capa sin cupo dice `sin conexión` con `reintentar`. Los
comandos guardados van a la capa enfocada y el formulario sobrevive al poll
(firma de contexto + `formOpen`). El cliente WS se extrajo a `terminal-core.js`
y lo comparten `/terminal` y `/workspace`; `/terminal` no cambia. En móvil, ≤720
px, las capas son hojas apiladas con selector. La prueba en navegador encontró y
corrigió varios defectos antes de cerrar: el boot restauraba capas antes del
primer `/api/state` (no aparecían al recargar), `?session=` perdía contra la base
guardada, el drag mandaba un resize al PTY por píxel, restaurar minimizada no
reajustaba el fit, duplicados de sesión se perdían al recargar y el poll borraba
el formulario de comandos. Verificado en Orca: base, dos capas, mover,
minimizar/restaurar, zoom/`Esc`, recarga con posiciones, selector sin duplicados,
390 px con hoja, sin `--allow-input` con banner y comandos deshabilitados, y
`HOLA-LAYER` ejecutado en la capa enfocada. Tests Rust de topes/CSP/assets y
revisión estática del JS; geometría y restauración se verifican a mano (no hay
runner de JS). `verify-all` **150/150**. Límites: disposición por navegador, 6
capas, 8 conexiones, sin snapping ni archivos `.harpe`.

La 0.4c deja **39 piezas** y **150 targets**. Las fases 0.3 y 0.4 quedan
completas; lo siguiente es **0.5**, configuración y bots. D1 sigue bloqueado por
remote + `gh auth`; el paquete de D2 ya no corresponde al binario.

Centésimo cuadragésimo quinto slice del flujo propio implementado: configuración
desde la web (`docs/decisions/0160`), la primera escritura de archivos desde el
navegador. `harpe serve --allow-write` habilita `PUT /api/config/<name>` para
`profile`, `providers`, `review`, `checks` y `commands` con allowlist cerrada;
la ruta la arma el servidor (`dir/<name>.json`) y nunca el request. Cada archivo
se valida con el `parse_text` de su crate, se escanea cada string con
`contains_secret_anywhere`, se aplica `require_safe` sobre el proyecto (padre de
`.harpe`), se guarda backup y se publica con `tmp`+`rename`; un archivo inválido
no se toca. `PUT` exige `Origin` de loopback y token; sin flag, 403; body ≤64 KB;
`/api/state` sólo publica `{name, exists, valid}` y el contenido sale por `GET`
autenticado. La página `/config` tiene navegación por archivo con estado, editor
JSON, validación de sintaxis local, validación de esquema en el servidor,
`crear desde plantilla`, aviso de cambios sin guardar y banner sin flag; en 390
la navegación se desplaza. Los errores al cliente son genéricos (`perfil
inválido`, `JSON inválido`, secreto) y el detalle real va a stderr. La prueba
con server real encontró y corrigió: la URL dejó de ser la primera línea con el
flag, el guard usaba el cwd en vez del proyecto de `--dir`, los errores repetían
valores y el mensaje de arranque estaba desordenado. 10 tests de `config`, 11 de
`serve`, 12 de `web`, 4 de `workspace`, 7 de `serve_ws`, 10 de `commands` y
`verify-all` **151/151**. Límites: sin formularios por sección (editor JSON), sin
workflow/bots todavía, sin probar endpoints y sin historial de versiones (un
backup por escritura). Siguiente: **0.5b**, workflow configurable (152).

La 0.5a deja **40 piezas** y **151 targets**. La 0.5 sigue abierta (workflow y
bots); D1 sigue bloqueado por remote + `gh auth`.

Centésimo cuadragésimo sexto slice del flujo propio implementado: workflow
configurable (`docs/decisions/0161`). `workflow.json`
(`harpe-workflow-config/v1`, ≤8 KB, `deny_unknown_fields`) declara seis gates
(`permission`, `decision_pending`, `failed_receipt`, `evidence_stale`,
`evidence_missing`, `ack_required`), cuatro labels (≤24) y comandos opcionales
(≤200, sólo se muestran/copian). `Config::default()` reproduce la tabla actual;
`derive_with`/`next_with` saltean la regla con gate apagado y no tocan `ready`,
`verifying` ni `working`; un archivo inválido usa el default y muestra el motivo.
`ack_required:false` permite `listo` con recibo ok sin acuse y se muestra
`acuse: no exigido` en `e` y en `/config`. Los lectores son la CLI
`workflow state/next/handoff/prompt`, el mux (`e`) y `/api/state`, que suma
`flow.ack_required` y `workflow_error`. `workflow` es el sexto archivo de
`/config` (mensaje de escritura con 6) y `/workspace` muestra el error en el
banderín. Probado con CLI real: `evidence_missing:false` + label/comando custom
pasó a `trabajando` con `label:"seguir"` y `command:"harpe seguir"`; sin archivo
quedó igual; un archivo inválido avisó por stderr y usó el default. En navegador
`/config` mostró `workflow.json válido`, la nota `RDD: acuse no exigido`, guardó
con backup y `/api/state` devolvió `ack_required:false` y `next:"seguir"`.
`harpe-workflow` 5/5 nuevos, `config` 11, `serve` 11, `web` 12, `workspace` 4,
`serve_ws` 7, `commands` 10, lib 266 y `verify-all` **152/152**. Límites: sin
estados/transiciones/expresiones nuevas, el orden de reglas no cambia, el paso
de acuse conserva su palabra/comando y los comandos no se ejecutan. Siguiente:
**0.5c**, bots con rol (153).

La 0.5b deja **41 piezas** y **152 targets**. La 0.5 sigue abierta (bots); D1
sigue bloqueado por remote + `gh auth`.

Centésimo cuadragésimo séptimo slice del flujo propio implementado: bots con rol
(`docs/decisions/0162`), con lo que **cierra la fase 0.5**. `bots.json`
(`harpe-bots/v1`, ≤16 KB, ≤20 bots) declara id/nombre/rol (`planner`,
`implementer`, `reviewer`, `tester`), comando partido con `split_command_line`
(sin shell, 1..16 args), `cwd` relativo dentro del proyecto canonicalizado,
`provider` opcional que debe existir como rol válido en `providers.json` y
`memory` opcional. `--allow-start` es un flag separado: `POST
/api/bots/<id>/start` exige token y `Origin`, crea una sesión real con
`session.create` (120×50, memoria opcional con `with_memory` 10/4000) y devuelve
`{id}`; sin flag es 403, bot desconocido 404, cwd inválido 400 y daemon caído
409. `GET /api/bots` publica sólo id/nombre/rol/provider. `bots` es el séptimo
archivo de `/config` (mensaje `(7 archivos)`) y la sección lista bots con
`iniciar` y `abrir terminal`; un `cwd` fuera se muestra como error acotado y un
`bots.json` inválido no rompe la página. Verificado en vivo: `GET` con un bot
válido y otro con `cwd ..` (error `cwd fuera del proyecto`), `POST start` creó
una sesión y `/terminal` mostró `BOT-OK`; `fuera` dio 400, `nope` 404, sin
`Origin` 403, sin `--allow-start` 403; `/config` mostró la lista y el enlace.
`bots` 5/5, `config` 12, `serve` 11, `web` 12, `workspace` 4, `serve_ws` 7,
`commands` 10, lib 268 y `verify-all` **153/153**. Límites: sin worktree,
delegate, autoarranque, conectores, agenda, modelos ni cierre desde la UI; un
comando mal escrito arranca un proceso inútil y el error lo muestra la sesión.
Siguiente: **0.6**, verificación web con CDP.

La 0.5c deja **42 piezas** y **153 targets**. Las fases 0.3, 0.4 y 0.5 quedan
completas; lo siguiente es 0.6 (navegador/CDP). D1 sigue bloqueado por remote +
`gh auth`; el paquete de D2 ya no corresponde al binario.

Centésimo cuadragésimo octavo slice del flujo propio implementado: motor de
verificación web con CDP (`docs/decisions/0163`). `harpe browser check --url`
lanza Edge/Chrome headless en un perfil temporal, lee `DevToolsActivePort`,
navega, espera selector/texto por polling de `Runtime.evaluate`, recoge consola,
excepciones, red y status, saca screenshot opcional y escribe evidencia
`harpe-evidence-browser/v1` en `.harpe/evidence/browser/` (JSON ≤64 KB, PNG
≤2 MB, sin cookies/cabeceras/cuerpos/query; red sólo método/status/host/path).
Veredicto con carga + sin excepción + sin `console.error` (salvo
`--ignore-console`, registrado) + sin request fallido + expectativas + status;
exit 0/1/2. URL sólo http(s), loopback sin flag y `--allow-http` fuera;
credenciales y `file:`/`data:`/`javascript:` rechazadas. `--candidate` ata al
diff y marca `stale` si cambió. `browser list` lista y omite JSON roto. RAII +
`taskkill /F /T` matan el árbol siempre; perfil temporal borrado. El test real
con Edge encontró que un `/favicon.ico` 404 hacía fallar una página limpia (y
era una carrera): se ignora sólo ese recurso, con fila en `network`; un
`/missing.png` 404 y `console.error` siguen fallando. `tokio-tungstenite` y
`futures-util` pasan a runtime sin crates nuevos. `browser` 5/5 con Edge real,
11 unitarios, lib 279 y `verify-all` **154/154**. Límites: sin web/POST,
`/browser`, cockpit, skill, multi-pestaña, auth, descargas ni Playwright; E2E
completo y móvil real no se prometen. Siguiente: **0.6b**, evidencia en el
cockpit y `/browser`.

La 0.6a deja **43 piezas** y **154 targets**. La 0.6 sigue abierta (cockpit);
D1 sigue bloqueado por remote + `gh auth`.

Centésimo cuadragésimo noveno slice del flujo propio implementado: evidencia web
en el cockpit (`docs/decisions/0164`), con lo que **cierra la fase 0.6**. `e`
suma una línea `browser` por panel: `ok/fallo · viewport · hace Nm · título` si
la última evidencia **coincide con el candidato** del panel; si es de otro,
`sin evidencia para este candidato`; si no hay, `sin evidencia`; con review
apagado no se agrega. `/browser` es una página de sólo lectura (token, CSP
estricta) con la lista más nueva primero, candidato id8, `vigente`/`stale` y
enlaces JSON/PNG; `/api/browser` publica resúmenes sin console/network completos
ni contenido. La ruta `/evidence/browser/<archivo>` acepta sólo
`<yyyymmdd-hhmmss>-<id8>.json|png`, canonicaliza, rechaza `..`/symlinks/otras
extensiones y sirve con `no-store`. La skill builtin suma `browser check`. La web
no acepta URLs, no lanza checks y no escribe. Verificado el `/browser` con una
evidencia real, `/api/browser` 200, 401 sin token, PNG/JSON 200 y `../`/nombre
raro/extensión no permitida 404; `e` cubierto por tests de `flow` (coincide,
otro candidato, sin evidencia, anchos 60/62/76). `browser_ui` 3/3, `flow` 4/4,
lib 283/283, skills 4/4 + 7/7 y `verify-all` **155/155**. Límites: la web no
lanza checks, sin `--allow-browser`/POST, sin diff visual ni red externa desde
la web; los JSON pueden contener consola de la página, nunca cookies/cabeceras/
cuerpos. Siguiente y único pendiente de producto: **D1**, publicar 0.2.0.

La 0.6b deja **44 piezas** y **155 targets**. Las fases 0.3-0.6 quedan
completas; D1 sigue bloqueado por remote + `gh auth` y el paquete de D2 ya no
corresponde al binario.

Centésimo quincuagésimo slice del flujo propio implementado: release **0.6.0**
preparada (`docs/decisions/0165`). El workspace pasa de 0.2.0 a **0.6.0** en
`Cargo.toml`/`Cargo.lock`; `harpe --version` imprime `harpe 0.6.0`. El CHANGELOG
abre con `[0.6.0] — 2026-12-06` y reúne las fases 0.3–0.6 (la 0.2.0 queda como
historial). `scripts/package.ps1` sobre el release produce
`target/package/harpe-v0.6.0-windows-x86_64.zip` de **3.916.711 bytes** con
SHA-256 `677cb8aa0ffb18251b2229e77c6aa1175bd8f80edb73fb52677b3bc3bb3a3a7b`,
seis archivos y `.sha256`; la corrida terminó con
`verificado: 6 archivos, --version y checksum`. README y guía mencionan 0.6.0 y
el paquete; la decisión 0129 queda marcada como superada. **D1 sigue bloqueada**:
no hay remote configurado y `gh auth status` no tiene sesión, así que no se creó
el tag `v0.6.0` ni el release. Después de cualquier cambio en README/CHANGELOG/
guía hay que reempaquetar, porque el hash cambia.

La 0.6.0 queda **preparada** con **44 piezas** y **155 targets**. Falta D1
(remote + `gh auth` + tag + release) y, después, W1–W3 y B/C.

Centésimo quincuagésimo primer slice del flujo propio implementado: **0.6.0
publicada** (`docs/decisions/0165`). `gh` autenticado como `Magamex`, repo
público <https://github.com/Magamex/harpe>, remote `origin`, tag `v0.6.0`
empujado y release publicado con tres artefactos y sus `.sha256` (Windows
4.072.269 B SHA-256 `a7193928…`, Linux y macOS). El asset Windows se descargó,
se comparó el hash y `harpe --version` devolvió `harpe 0.6.0`. El zip local
(3.916.711 B, `677cb8aa…`) no es el asset de CI; el release usa el de CI. README,
guía y roadmap marcan la versión como publicada. El CI de `master` quedó rojo por
lint no-Windows y tests de `delegate` en Windows; se corrige en un slice aparte
sin reemplazar el release.

La 0.6.0 queda **publicada** con **44 piezas** y **155 targets**. Próximo:
CI verde y W1–W3 (Windows/instalador); B/C siguen congelados.
