# Harpe

Terminal multiplexor nativo en Rust para supervisar agentes de código en paralelo.

Harpe combina lo mejor de Herdr (persistencia, SSH, binario chico), Orca (worktrees,
review de diffs), T3 Code (UX pulida, hilos tipo inbox) y Warp (bloques de comando
y salida, vista de agentes), con un flujo de trabajo propio nativo de la terminal.

Harpe ya no se define por paridad de mux. Su identidad es un **cockpit local y
determinista para flujos ODD/RDD** -Organic y Receipt-Driven Development, con
Gentle-AI como referencia-: agnóstico de agente y modelo, sin dependencia de la
nube. Cualquier agente corre en un panel, incluido uno que use un LLM local; O2
ya hace visible el proveedor declarado (`.harpe/providers.json`) en `e` y `K`,
sin llamarlo. Windows-first es una ventaja de calidad y distribución, no la
identidad; la paridad de teclas y vistas con otros mux queda congelada. Ver
`docs/decisions/0149`, `docs/decisions/0150` y el [roadmap](docs/roadmap.md).

## Estado

Fase 0 cerrada en Windows: detector con captura independiente, sonda de 10 min
(`PRUEBA1_PROBE OK`) y revisión visual de 30 min (`PRUEBA1 VISUAL OK`); la
prueba de resistencia de 1 h terminó con `SOAK OK`. El attach interactivo con
OpenCode ya quedó verificado (prompt, Esc, flechas, pegado, resize, foco, clic
y Ctrl+Shift+Q).
Seguimos con el MVP fase 1: ya está la vista de agentes con estados del
detector, notificaciones y recursos acotados, y el multiplexor con paneles,
pestañas, workspaces, prefijo, mouse y ciclo de layouts. Todo se ejecuta con
un único binario, `harpe`. No apto para uso en producción.

Versión `v0.43.0` (2026-12-16), **publicada**: el instalador per-user y el
zip portable están en el
[release](https://github.com/Magamex/harpe/releases/tag/v0.43.0), junto con el
[CHANGELOG](CHANGELOG.md) y la [Guía de inicio](docs/guia-inicio.md).

## Inicio rápido (Windows)

[Guía de inicio](docs/guia-inicio.md)

### Instalar en Windows (sin compilar)

Hay dos formas. La 0.43.0 publica un instalador per-user y el zip portable.

**Instalador per-user (recomendado).** Descargá
`harpe-v0.43.0-windows-x86_64-setup.exe` y su `.sha256` desde el
[release 0.43.0](https://github.com/Magamex/harpe/releases/tag/v0.43.0).
Verificá el hash y ejecutá el EXE. No pide administrador: instala en
`%LOCALAPPDATA%\Programs\Harpe`, agrega esa carpeta al PATH del usuario y deja
una entrada para desinstalar desde "Aplicaciones instaladas". No toca los
`.harpe/` de tus proyectos.

```powershell
Get-FileHash .\harpe-v0.43.0-windows-x86_64-setup.exe -Algorithm SHA256
# comparar con la línea del .sha256
```

Windows puede mostrar SmartScreen porque el instalador no está firmado: el
checksum protege la integridad, no la autenticidad.

**Zip portable.** El zip `harpe-v0.43.0-windows-x86_64.zip` mantiene la vía sin
instalación. Descomprimí y ejecutá `harpe.exe`; si querés usarlo desde cualquier
terminal, agregá esa carpeta al PATH del usuario a mano. Para desinstalar, borrá
la carpeta.

Los datos van a `.harpe/` del proyecto y el daemon corre por usuario. Para
compilar desde el repo, seguí el resto de esta sección. Ver
`docs/decisions/0166`.

### Comprobar si hay una versión nueva

`harpe update --check` consulta los tags del repo público y dice si hay una
versión más nueva:

```powershell
harpe update --check          # p. ej. harpe 0.42.0 · última 0.43.0 · actualización disponible
harpe update --check --json   # harpe-update-check/v1
```

Sólo comprueba: no descarga, no escribe archivos y no se actualiza solo. El
instalador y el zip se bajan del [release](https://github.com/Magamex/harpe/releases)
como hasta ahora. Si no hay red o `git` falla, termina con código 2 y explica el
motivo.

### Detectar modelos locales

`harpe providers detect` lista los runtimes de modelos que ya tengas corriendo
en esta máquina (Ollama en `127.0.0.1:11434`, LM Studio en `1234`, llama.cpp en
`8080`) y los modelos que exponen:

```powershell
harpe providers detect          # una línea por runtime alcanzable
harpe providers detect --json   # harpe-providers-detect/v1
```

Sólo mira loopback, no descarga modelos ni ejecuta prompts, y no escribe nada.
Si hay `.harpe/providers.json`, suma los endpoints declarados que sean loopback;
un endpoint LAN o remoto no se toca.

En el mux, `K` muestra `local: …` con los runtimes detectados (y `local: sin
runtimes` si no hay); `r` refresca la detección si el dato tiene más de 30 s.
La detección corre en segundo plano, así que `K` no se bloquea. En `/config`,
al editar `providers`, el panel *modelos locales detectados* lista los runtimes
y modelos y ofrece botones default/worker/reviewer que completan el JSON (sin
escribirlo): revisá y guardá con el botón existente; requiere `--allow-write`.

### Proyectos, árbol y visor

`harpe serve --project <ruta>` (repetible) suma proyectos a la corrida; también
se incluyen el proyecto de `--dir` y los de las sesiones vivas. Abrí
`/projects` para ver el árbol de cada proyecto y un visor de archivos de sólo
lectura con números de línea:

- `.git` y sus alias de Windows (`.GIT`, `.git.`) no se listan ni se abren;
  symlinks y `..` se rechazan.
- Máximo 500 entradas por directorio y 256 KiB por archivo; los binarios se
  avisan sin mostrar contenido.
- No edita, no crea y no borra archivos.

En una terminal, iniciar el daemon; en otra, crear una sesión y adjuntar:

```powershell
.\target\release\harpe.exe server serve
.\target\release\harpe.exe server new -- cmd.exe /c opencode
.\target\release\harpe.exe server attach <id>
```

`Ctrl+Shift+Q` desadjunta y deja la sesión viva en el daemon.

Para supervisar todas las sesiones, usar la vista de agentes:

```powershell
.\target\release\harpe.exe agents
```

Muestra estado detectado, si necesita decisión, el scrollback usado/límite y un
resumen de recursos del árbol de procesos (memoria, CPU sumada e hijos) por
agente. `↑/↓` o `j/k` seleccionan, clic en la lista selecciona, `Enter` adjunta
a la sesión elegida y `q` sale. La notificación aparece cuando un agente pasa a
esperar una decisión; avisar de nuevo requiere una nueva transición. Las
sesiones delegadas se marcan `[delegado]` en la fila y el detalle añade
`delegado: sí`. Un agente puede declarar su propio estado por `OSC 7501`; ver
«Declarar estado desde un agente» más abajo.

Para ver agentes en paneles simultáneos:

```powershell
.\target\release\harpe.exe mux
```

Abre un panel por sesión viva (o pasá ids como argumentos). `Ctrl+B` arma el
prefijo: `Espacio` cambia el layout (`even-horizontal`, `even-vertical`,
`main-horizontal`, `main-vertical`, `tiled`), `n`/`p` o `↑`/`↓` mueven el foco,
`0..9` elige panel, `d` y `q` salen. Arrastrar un borde interno redimensiona ese
par de paneles; `tiled` y el zoom no se arrastran. El clic selecciona panel y
`Ctrl+Shift+Q` desadjunta desde cualquier panel. Con el prefijo armado, `P`
compone el prompt acotado del panel enfocado: el modal `pegar prompt` muestra un
extracto acotado, líneas, bytes y el perfil del panel antes de pedir `y/N`, y
`y` lo pega sin `Enter`. `p` sigue moviendo el foco. El prefijo
se repite para enviarlo al PTY (`--prefix ctrl-a` lo cambia). El PTY sigue el tamaño del panel
(mínimo 40x24) y el viewport sigue al cursor, así que no se pierde lo escrito en
paneles angostos. `Done` significa "idle esperando input": esas sesiones sí se
redimensionan; solo un proceso muerto conserva su último frame.

`Prefijo + G` abre el diff del panel enfocado, de sólo lectura: usa el worktree
si el panel es delegado y el cwd del mux si es humano. Muestra archivos, líneas
y estado con topes (6.000 líneas o 512 KB de parche, 1.500 por archivo); `n`/`p`
cambia de archivo, `y` copia la ruta y `Esc` cierra. Ver `docs/decisions/0125`.

`Prefijo + C` compara los paneles de un tab `fan-<hash8>` con 2 o más paneles:
una fila por panel con archivos y líneas, y debajo hasta 12 rutas que difieren o
están en un solo panel. `j`/`k` elige, `Enter`/`Tab` abre el diff de ese panel,
`r` refresca y `Esc`/`q` cierra; no hay merge. Ver `docs/decisions/0126`.

En el diff de `G` o `C`, `a` anota la línea enfocada, `e` reedita, `x` borra,
`A` lista las notas y `w` exporta. La nota admite 200 caracteres y el gutter
marca las vivas (`●`) y las perdidas (`·`); `w` deja el handoff en
`.harpe/annotations/<id8>.md` con backup y no envía nada al agente. En la lista
`A`, `/` o `f` filtra por archivo, nota, tipo o línea; `Enter` aplica y `Esc`
limpia antes de cerrar. Ver `docs/decisions/0127` y `docs/decisions/0140`.

El diff numera líneas reales (la nueva en `+`/contexto, la vieja en `-`) y el
handoff exporta esa línea; una nota cuyo texto ya no aparece sale `(perdida)` en
la lista y el export. `L` copia `archivo:línea` de la fila actual y, en la lista
`A`, `y` copia la nota seleccionada (sólo la ruta si está `(perdida)`). Ver
`docs/decisions/0137` y `docs/decisions/0139`.

`Prefijo + i` abre la cola de mensajes del panel enfocado: `Enter` encola sin
enviar y el mensaje sale cuando el panel pasa a `Done` (uno por transición), o
al pulsar `Enter` en la lista y confirmar `y/N` para enviarlo ya. La cola admite
5 mensajes de hasta 500 caracteres, muestra `· N en cola` en el título y se
descarta al cerrar el panel. En la lista, `e` edita el seleccionado: `F2` guarda
con el mismo id y orden y `Esc` cancela. Ver `docs/decisions/0128` y
`docs/decisions/0141`.

`Prefijo + B` difunde el mismo mensaje a los paneles de un tab
`fan-<hash8>` con 2 o más: lista destinatarios, preflight todo-o-nada (si falta
uno o una cola está llena, no encola nada), confirma con `y/N` y encola en cada
cola; no envía, cada una drena al quedar idle. Ver `docs/decisions/0130`.

En la cola y en la difusión, `Enter` agrega una línea y `F2` envía; el borrador
admite 2.000 caracteres y 40 líneas. Un mensaje multilínea sólo va a paneles que
declaran bracketed paste (2004); sin ese modo se rechaza al encolar
(`el panel no acepta pegado`) y una línea sigue igual. Ver
`docs/decisions/0131`.

`Prefijo + I` abre la bandeja de lo pendiente en todos los tabs y workspaces:
permiso, error, cola o cerrado con trabajo, en ese orden y una fila por panel.
`Enter` salta al panel, `r` refresca y el tope es 12 filas con `+N más`; es de
sólo lectura y `harpe agents` sigue siendo la vista completa. La fila muestra a
la derecha cuánto lleva en ese estado, y el detalle de la seleccionada agrega la
edad de la última salida y la última línea del tab activo; un tab oculto dice
`sin vista`. Ver `docs/decisions/0132` y `docs/decisions/0145`.

`Prefijo + K` muestra las capacidades del panel enfocado: agente detectado,
pegado, mouse, foco, pantalla alterna y cursor; instrucciones, skills y prompt
inicial con su fuente (`runtime`, `verificado`, `manual` o `?`), más permisos,
bloqueo, delegación y token. `r` refresca. No inventa: sólo OpenCode está
verificado y `?` no es `no`. Ver `docs/decisions/0133`.

`Prefijo + Y` cambia la confianza de entrada de un panel delegado: `asistido`
(pide la primera vez), `autónomo 15 min` (pase con badge `[pase 14m]`) o
`manual` (los controles piden siempre). Gobierna sólo la entrada que Harpe
reenvía; no son los permisos del agente, y un panel humano no se gatea. Ver
`docs/decisions/0134`.

`Prefijo + O` abre la salida reciente del panel enfocado: `t` alterna
filtrada/cruda, el pie cuenta duplicados, blancos y recortes, `y` copia el modo
visible y `w` guarda el log crudo en `.harpe/logs/<id8>.log` con backup. `/`
busca en la salida, `n`/`p` recorren y `Enter` salta al panel en esa línea. La
salida puede contener secretos; el filtro no cambia el panel en vivo. Ver
`docs/decisions/0135` y `docs/decisions/0144`.

`Prefijo + X` busca en todos los paneles del tab activo y agrupa los resultados
por panel; el tope de 200 se reparte y el cupo que sobra se redistribuye.
`Enter` salta al panel y a la línea, `r` recalcula y `Esc` cierra sin mover
nada. `/` sigue buscando en un solo panel. Ver `docs/decisions/0136`.

`Prefijo + Z` amplía el panel enfocado a todo el cuerpo del tab, con la barra de
tabs visible; `Z` o `Esc` vuelven al layout anterior. Los paneles ocultos no se
redimensionan y el zoom no se guarda. Ver `docs/decisions/0138`.

`Prefijo + H` sobre un panel delegado escribe un paquete de relevo en
`.harpe/handoffs/<id8>.md` y copia la ruta: identidad del panel, tarea, worktree,
repo, handoff original, candidato, cambios y anotaciones con su línea real. No
mueve worktree, git ni conversación; sirve para lanzar al próximo agente. Ver
`docs/decisions/0142`.

`Prefijo + :` abre la paleta de acciones: escribí el nombre, la descripción o el
atajo (incluye `j`/`k`), movete con flechas y `Enter` ejecuta la misma acción que
la tecla, con sus guardas. `Esc` cierra. Ver `docs/decisions/0143`.

Un id terminado ya no tumba el mux: `harpe mux <id>` sale con un error que
sugiere crear la sesión. Si una sesión muere por fuera, el layout se conserva y
`r` lo refresca. Ver `docs/decisions/0122`.

`Prefijo + h` abre `Avisos · N` con los últimos 20 avisos del mux (tiempo
relativo, `j`/`k`, `Enter`/`i` para el detalle, `y` para copiar y `Esc`/`h` para
volver). También entran los avisos del pie del picker (retiro, copia, errores),
marcados `picker ·` en la lista y con `origen:` en el detalle; el toast sigue
igual y el historial vive en memoria: no se guarda en disco. `/` filtra el
historial por texto u origen (`mux`/`picker`); `Enter` aplica, `Esc` limpia, el
título pasa a `Avisos · V/T` y las acciones operan sobre lo visible; al cerrar se
descarta. Ver `docs/decisions/0108`, `docs/decisions/0109` y
`docs/decisions/0111`.

Cada título de panel incluye su panel de recursos compacto: memoria del child y
sus descendientes, CPU sumada (puede superar 100% en multicore) y cantidad de
hijos, p. ej. `90.0 MiB · 12% · 3p`. El daemon toma una muestra por segundo; el
mismo dato aparece en el detalle de `harpe agents` y en `harpe server stats`.
El segmento se colorea por umbral: amarillo desde 512 MiB o 50% de CPU, rojo
desde 1 GiB o 90%; los hijos no cambian la banda. No se lee texto de prompts ni
se envía información fuera de la máquina. Ver `docs/decisions/0083`.

Para usarlo como terminal pura, sin estados de agente:

```powershell
.\target\release\harpe.exe mux --plain
```

`--plain` quita el icono de estado de los títulos y, en el picker, el estado y
la evidencia (`rev:`, `a:`, `d:`, `p:`), pero conserva paneles, tabs,
workspaces, foco, mouse, layouts, resize, pegado y el panel de recursos. No
cambia el daemon ni la vista `agents`. Ver `docs/decisions/0014`.

Con `--notify` (o automático en terminales soportadas) el mux emite una
notificación OSC 9 cuando un panel entra en «necesita decisión» y la ventana no
tiene foco; `--no-notify` la apaga y `--plain` gana. Depende del terminal:
Windows Terminal, iTerm2, WezTerm, kitty y VS Code la muestran; conhost y GNOME
no. Ver `docs/decisions/0121`.

Para separar trabajos en pestañas y workspaces (solo en el cliente, sin tocar el
daemon):

```powershell
.\target\release\harpe.exe mux --tab 'proyecto/repo:aaa,bbb' --tab 'proyecto/tests:ccc' --tab 'otro/docs:ddd'
```

Cada `--tab` es `[workspace/][nombre:]id1,id2,...` y se puede repetir. Con el
prefijo armado, `t`/`T` cambia de pestaña y `w`/`W` de workspace (ambos con
wrap); también se puede hacer clic en la barra superior. Cada pestaña recuerda
su foco y su layout. Solo la pestaña activa mantiene conexiones y buffers: las
ocultas se desadjuntan al cambiar y vuelven a conectarse al volver. Si no se
pasan `--tab`, todo sigue funcionando como un único tab con los ids dados (o
con todas las sesiones vivas). `Prefijo + m` mueve el panel enfocado al tab
siguiente y `M` al anterior, dentro del workspace, conservando layout y foco del
destino; si el origen queda vacío se retira y el destino pasa a activo.
`Prefijo + >` y `<` mueven el panel enfocado al tab activo del workspace
siguiente o anterior, con la misma conservación; si el origen queda vacío se poda
y el destino pasa a activo. `Prefijo + ,` y `.` mueven el tab activo una posición
a izquierda o derecha con su layout, foco y paneles; en los bordes avisa, el
orden guardado sólo cambia con `s`, y `t/T`, `m/M` y `<`/`>` usan la vecindad
nueva. `Prefijo + r` renombra el tab activo y `R` el workspace, con un overlay de
24 caracteres (`Enter` guarda, `Esc` vuelve); vacío, duplicado o un nombre que
parezca secreto se rechazan, y `s` persiste los nombres en el layout.
`Prefijo + N` crea un workspace nuevo con el panel enfocado (tab propio, nombre
`workspaceN` y layout heredado) y lo activa; si el origen queda vacío se poda. Se
renombra con `r`/`R` y `s` lo guarda. El hueco del topbar muestra `ws <nombre>`
(recortado) cuando el workspace tiene nombre propio. Ver `docs/decisions/0011`,
`docs/decisions/0110`, `docs/decisions/0112`, `docs/decisions/0113`,
`docs/decisions/0114` y `docs/decisions/0116`.

Los avisos efímeros (4 s) se muestran en una línea amarilla bajo la barra, a
ancho completo, sin tapar modales ni redimensionar paneles; un clic sobre esa
línea la descarta. Los avisos con ruta muestran el nombre del worktree
(`retirada: <nombre>`), y la ruta completa sigue en `delegate list` y `trace`.
Ver `docs/decisions/0095`.

La gestión de tabs ya no requiere reiniciar: en la barra superior, el botón
`[+] nuevo` crea un tab con las sesiones que elijas y `[x] cerrar` cierra el tab
activo. Con el prefijo armado, `c` y `x` hacen lo mismo, y `a` agrega sesiones
al tab actual. Sólo el clic izquierdo activa estos controles: pasar el mouse
por encima no cambia de pestaña, de panel ni cierra nada. El picker muestra
sólo las sesiones vivas: `↑/↓` o `j/k` mueven, Espacio o clic alternan la
selección (varias a la vez), `Enter` confirma y `Esc` cancela. Con el picker
abierto, `/` filtra con los mismos prefijos de `harpe agents` (`estado:`,
`flujo:`, `paso:`, `rev:`, `a:`, `d:`, `delegado:`), espacios como Y y texto
libre; `delegado:si` y `delegado:no` separan paneles ajenos de humanos. Un `-`
delante de un prefijo excluye (`-rev:off`), mientras un prefijo desconocido con
guion sigue siendo literal; `Esc`
cierra la barra y restaura todas las filas. `memoria:` (o `mem:`) y `cpu:`
filtran por banda (`alta`, `media`, `baja`) y `consumo:` combina ambas con la
peor; la negación permite pedir "al menos media". Con la barra cerrada, `o`
recorre el orden `daemon → memoria → cpu` (descendente) y el pie muestra
`orden: memoria` o `orden: cpu`. `D` sobre la fila enfocada abre el formulario
de delegación: comando, motivo (`explorar`/`paralelo`/`verificar`) y tarea
opcional, que es una lista de las tareas de `.harpe/tasks` con `sin tarea` por
defecto (`Tab` llega, `j`/`k` elige y `Enter` planifica; no se escribe texto);
la lista de rutas arranca completa (`[x]`), `Tab` llega a `rutas`,
Espacio marca o desmarca y `a` alterna todas; `Enter` planifica con exactamente
lo marcado y `y/N` crea un worktree aislado y un panel con token en memoria. Sin
foco se ve `rutas: N/M · Tab para elegir`. El candidato sale del diff y de los
archivos no rastreados (sin `.harpe/`), y `apply` copia ese estado al worktree
sin commit. `v` dentro de
la confirmación muestra el handoff completo y `j`/`k` lo desplazan. Para un CLI
que no sea OpenCode, escribe el handoff con `@harpe-delegation@`. `b` retira la
delegación enfocada tras `y/N`, y `x`/`X` pueden cerrar paneles delegados cuando
el mux conserva su token. El mismo `D` acepta hasta tres comandos (ranuras 1–3,
`Tab` las recorre antes del motivo): con más de uno se crea un fan-out del mismo
candidato congelado en worktrees hermanos `-fan1..N`, primero todos los worktrees
y después todos los paneles, en un tab nuevo `fan-<hash8>` para compararlos lado
a lado. Un fallo a mitad avisa
`fan: <hechos> de <total> worktrees; fan<n> falló: <motivo>` sin dejar paneles
huérfanos; el fan-out sólo sale de un panel humano y el cuarto panel se rechaza
(`MAX_PANELS = 3`). La comparación es visual: no hay diff ni merge. Ver
`docs/decisions/0123`. `V` sobre una fila delegada abre un modal de dos pasos
(1 valió / 2 no valió / 3 incierto y una nota de hasta 200 caracteres) y
registra el veredicto en `<repo>/.harpe`, que se refleja en `value` y `list`; sin
nota no registra y un error deja corregir en el modal. Ver
`docs/decisions/0097`. `L` abre el inventario `Delegaciones`: un resumen y una
fila por delegación con estado, nombre del worktree, motivo, hash y costos;
`j`/`k` mueve, `y` copia la ruta completa, `r` recarga y `L`/`Esc` vuelven.
Desde el inventario, `b` retira una fila sin panel tras `y/N` con el motor de
`delegate remove` (`0102`) y, si el mux conserva su token, también una fila viva:
el modal avisa `cierra el panel <id8> y borra el worktree` y usa
`session.retire`; sin token muestra el comando exacto de `harpe server retire` y
dos sesiones sobre la misma ruta se rechazan. `sin ruta` no se retira; el pie
indica `b retira`. Ver `docs/decisions/0107`.
Valorar sigue siendo `V` en la lista de sesiones. Ver `docs/decisions/0098` y
`docs/decisions/0102`. El pie acorta los avisos largos y muestra `i detalle`;
`i` abre `Aviso · detalle` con el texto completo y `y` lo copia. Con el detalle
abierto sólo `y`/`i`/`Esc` actúan. Ver `docs/decisions/0104`. `/` filtra en vivo
por estado, motivo, nombre o hash; `Enter` aplica, `Esc` limpia, `r` conserva el
filtro y el foco, y `b`/`y` operan sobre lo visible; sin coincidencias muestra
`Sin coincidencias`. Ver `docs/decisions/0106`.
Cada fila muestra id corto, estado,
`rev:<nivel>`, `a:<n>`, `d:<n>`, `p:<paso>` y el resumen de
memoria/CPU/hijos antes del comando, coloreado por umbral (amarillo/rojo); las filas
delegadas llevan `[delegado]`. `--plain` oculta estado y evidencia pero conserva
el marcador de delegación; `--severity high` reduce `a:` a alto+medio. Las filas con decisión o
bloqueo aparecen primero y el resto conserva el orden del daemon; `--plain` no
reordena. Cuando hay más filas que alto tiene el overlay, el título muestra el
rango visible (`1-12/14`) y el pie la posición enfocada (`?13/14`). Con la barra
de filtro cerrada, `n` abre un formulario para lanzar una
sesión nueva: escribe el comando, Enter lo crea y Esc vuelve. `Tab` cambia al
campo `cwd`: vacío usa el cwd del mux, y una ruta relativa se resuelve contra
él. Las comillas
dobles agrupan espacios, las barras invertidas se conservan, no hay shell ni
expansión (`server new --cwd <ruta>`
permite elegirlo desde la CLI). `y` copia el id de la fila enfocada y `c` su
comando al portapapeles del sistema, con el mismo recorte de 512 caracteres y
sin controles que la barra lateral. `x` pide `y/N` y cierra esa sesión si es
humana y no es el último panel del mux; `X` cierra las filas seleccionadas con
la misma confirmación. Los paneles delegados se cierran con `x`/`X` cuando el mux
conserva su token, y `b` los retira; sin token, el cierre sigue pidiendo
`--token`. `r` vuelve a leer `session.list`, conserva la consulta y la
selección por id, muestra las sesiones creadas o cerradas fuera del mux y poda
los paneles de las que ya no están; si todas desaparecieron, conserva el layout
para poder desadjuntar. Cerrar
un tab
sólo desadjunta: no mata la sesión en el daemon. El último tab no se puede
cerrar. Ver `docs/decisions/0013`, `docs/decisions/0065`,
`docs/decisions/0066`, `docs/decisions/0067` y `docs/decisions/0068`.

El layout del mux ya se puede guardar y recuperar. Con el prefijo armado, `s`
abre un modal `y/N`: `y` escribe `.harpe/mux-layout.json` con backup y reemplazo
atómico, y también los ratios de los paneles en `.harpe/mux-ratios.json` (un
sidecar para no cambiar el layout) y `mux-last.json` con lo necesario para
reabrir sesiones (ver «Reabrir sesiones guardadas»); `n` no toca archivos. Para
volver al mismo workspace, tab, foco, layout y ratios, arranca con
`harpe mux --restore-layout`; las sesiones que ya no estén vivas se omiten con
aviso y no se crea ninguna nueva. Ver `docs/decisions/0048` y
`docs/decisions/0146`.

Los paneles delegados también pueden entrar al mux. Pasa cada token devuelto
una sola vez por `harpe server delegate` con `--token ID=TOKEN` (repetible) antes
de los ids finales; el token queda sólo en memoria y nunca aparece en
`session.list`. Los paneles delegados sin token se omiten con un aviso. Todo
panel delegado se marca como ajeno: la primera tecla, pegado o clic se descarta y
abre un aviso `y/N`; al aceptar queda habilitado sólo durante esa ejecución del
mux. Las sesiones humanas siguen igual. Ver `docs/decisions/0029`.

```powershell
.\target\release\harpe.exe mux --token panel-1=abc --tab 'work:panel-1,humano'
```

### Reabrir sesiones guardadas

El sidecar `mux-last.json` (`harpe-mux-last/v1`, en el perfil) se mantiene solo
mientras el mux está abierto: guarda `cwd`, comando y título de las sesiones
humanas vivas, con el árbol primero, sin duplicados y sin delegadas. El
autoguardado corre en el poll de estado (1 s) y sólo escribe cuando cambia una
firma barata (ids, `cwd`, comando y título saneados); además escribe al salir
(`Prefijo+d`, `Prefijo+q`) y al cerrarse el último panel. Escribe con
guard+backup y tmp+rename, y un fallo no corta el mux.

`Prefijo+s` sigue siendo la foto explícita: escribe layout, ratios y sidecar en
un paso, con `y/N` y el mismo guard. El guardado manual **no fusiona**: deja sólo
las vivas y descarta las cerradas. El autoguardado sí fusiona por `id` (el vivo
gana) y conserva las cerradas **7 días**; una que el mux ve cerrarse arranca su
TTL en ese momento. Los topes son 50 entradas, 64 KB, 16 argumentos de 200 bytes,
título de 120 caracteres y `cwd` de 1024, y se aplican después de fusionar; con
cero sesiones vivas no se borra el archivo. Si el manual falla, el layout ya
guardado queda y el aviso dice `reabrir no`.

`Prefijo+o` (o `reabrir sesión` en la paleta) lista lo guardado y abre la fila
enfocada en un tab nuevo. La sesión es nueva: id nuevo, `Unknown`, sin scrollback
y sin decisión pendiente; hereda sólo comando, `cwd` y título. Una entrada cuyo
`cwd` ya no existe se ve deshabilitada con el motivo.

En la home, con `--allow-start`, el bloque `reabrir` lista las sesiones
guardadas y un clic crea la sesión y abre su tab. La página manda sólo el id:
`GET /api/reopen` lista y `POST /api/sessions` recibe
`{kind:"reopen", entry:"<id>"}`. El comando y el `cwd` salen del sidecar del
servidor; un cuerpo con `command`, `cwd` o `path` responde 400, y el `cwd` tiene
que caer dentro de un proyecto creable (`--project` o `--dir`). Sin
`--allow-start` los botones quedan deshabilitados.

Una sesión que ya estaba viva al arrancar el mux no entra hasta un cambio o una
salida limpia, y una que se crea y se cierra entre el último poll y la salida
(~1 s) puede no quedar registrada. Un archivo editado a mano con una delegada no
se puede filtrar: el formato no guarda la marca. `--restore-layout` sigue siendo
opt-in y no reabre sesiones: restaura layout y ratios y omite las sesiones
muertas. El `cwd` se guarda sin el prefijo verbatim de Windows (`\\?\`), que hacía
que `cmd.exe` arrancara en `C:\Windows`.

## Declarar estado desde un agente

Un programa puede decir en qué estado está por su salida estándar, sin plugin:
`OSC 7501`. La secuencia es `ESC ] 7501 ; body ST`, con `ESC` = `0x1b` y `ST` =
`ESC \` (también se acepta `BEL`). El `body` va en pares `clave=valor` separados
por `:` (también se acepta `;`):

- `state=idle`, `working`, `done`, `blocked`, `error` o `clear`. `idle` y `done`
  se ven como `Done`; `clear` borra la declaración.
- `kind=permission`, `question` o `auth`; sólo cuenta junto a `blocked`.
- `msg` y `title` en base64 UTF-8, así que `;`, `=` o acentos no rompen el
  parser. Se recortan a 120 caracteres; esta versión muestra `msg`, y `title` se
  acepta y valida pero no se pinta.

Para preguntar si el terminal lo soporta, `OSC 7501;?`:

```powershell
$e = [char]27
[Console]::Write("$e]7501;?$e\")
```

`harpe` responde en el PTY con el mismo `OSC 7501` y la lista fija
`states=idle,working,done,blocked,error:kinds=permission,question,auth`. Un
bloqueo con motivo y mensaje (el mensaje va en base64):

```powershell
$e = [char]27
$msg = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes('¿Permito el deploy?'))
[Console]::Write("$e]7501;state=blocked:kind=permission:msg=$msg$e\")
```

La secuencia literal queda `ESC ] 7501 ; state=blocked:kind=permission:msg=… ST`.
En bytes: `\x1b]7501;state=blocked:kind=permission:msg=wr9QZXJtaXRvIGVsIGRlcGxveT8=\x1b\\`,
con `\x1b` = `ESC` y `\x1b\\` = `ESC \` (`ST`).

Con la declaración:

- Manda sobre la heurística de pantalla y pierde ante un evento del plugin:
  `plugin > declarado > heurística`.
- `blocked` es un estado propio (`Blocked`), no un permiso: la bandeja lo muestra
  como `bloqueo`, con el orden `permiso > bloqueo > error`, y el workflow lo
  trata como «necesita decisión» con la regla `blocked`. No concede permisos.
- La home marca la fila con `declarado` y deja `kind`, el mensaje y la edad en el
  tooltip (`hace 45s`, `hace 3m`); `Prefijo + K` suma `bloqueo: sí/no`.
- `state=clear`, la muerte del proceso (`working` y `blocked` se descartan;
  `done` y `error` quedan) o 10 minutos sin reafirmar devuelven la sesión a la
  heurística. Si el agente no declara nada, todo sigue por heurística, como
  antes.

## Panel web local (`harpe serve`)

La superficie web de Harpe es una página servida por el propio binario, sin
Node, sin build y sin CDN. Muestra las sesiones del daemon, su estado, el paso
de workflow, el diff, la bandeja y el routing; con `--allow-input` además se
trabaja en una **terminal real** en el navegador. No hay navegador/CDP ni
escritura de archivos.

```powershell
.\target\release\harpe.exe serve
# imprime: http://127.0.0.1:54321/?t=<token>

.\target\release\harpe.exe serve --allow-input
# además permite escribir en la terminal; el resize sigue siendo opt-in
```

Abrí esa URL: el token pasa a una cookie `HttpOnly` y la barra queda en `/`. El
servidor escucha sólo en `127.0.0.1`, bloquea hasta Ctrl+C y no crea daemon. Si
el daemon no está, la página carga igual y avisa `daemon no responde`.

- `--dir <ruta>` lee el perfil, el layout y el `.harpe` del proyecto (por
  defecto `.harpe`).
- `--port <n>` fija el puerto; `0` (por defecto) elige uno libre.
- `--token <t>` fija el token para tests o scripts; por defecto es un UUID por
  corrida. Vacío es error.
- `--open` abre el navegador; por defecto sólo imprime la URL.
- `/api/state` devuelve el JSON que consume la página (`harpe-web/v1`); sirve
  para scripts con `Authorization: Bearer <token>`.
- `--allow-input` habilita escribir en el PTY desde `/terminal`; sin el flag la
  terminal es de sólo lectura y lo avisa. `--allow-resize` habilita cambiar el
  tamaño del PTY (afecta a todos los viewers, incluido el mux) y es otro flag.
- `--panel-token <id|id8|label>=<token>` permite adjuntar un panel delegado; el
  token se resuelve contra `session.list` en cada attach y nunca sale del
  proceso.
- `--allow-start` habilita iniciar bots desde `/config` y, en `/home`, **crear,
  reabrir y cerrar** sesiones (shell del sistema, un bot declarado o una sesión
  guardada). Sin el flag esos controles quedan deshabilitados y el POST responde
  403.
- `--allow-github` habilita `GET /api/github` (`harpe-github/v1`): por proyecto,
  el PR abierto más reciente con sus checks y revisión, las listas cortas de PRs
  e issues y la ventana `issues_recent` de hasta cinco issues recientes (para los
  avisos), en una sola llamada `gh api graphql` batcheada. También habilita
  `GET /api/github/pull` (`harpe-github-pull/v1`) y `GET /api/github/issue`
  (`harpe-github-issue/v1`), los detalles bajo demanda de un PR y de un issue:
  por clic, un `gh pr view` / `gh issue view` y una consulta GraphQL acotada de
  los últimos 5 comentarios, en paralelo y bajo el mismo presupuesto de 3 s y la
  misma caché de 30 s, con modal propio en la home. Apagado por defecto: sin el
  flag la home muestra `github: off` y no invoca a `gh`. Usa `gh` y su sesión;
  sólo `github.com`, sólo lectura, caché de 60 s (`?refresh=1`, 30 s para cada
  detalle) y presupuesto de 4,2 s (4,0 s para `gh`, 3 s para el detalle).
- `/home` es el cockpit: árbol de proyectos con visor, sesiones, bots y hasta
  tres pestañas de terminal con una sola conexión viva (la oculta no reconecta;
  el contenido vuelve por snapshot). Crear no acepta texto libre: el cuerpo es
  `{kind:"shell"}`, `{kind:"bot", id}` o `{kind:"reopen", entry}` y el servidor
  resuelve el comando; un panel delegado se cierra con su `--panel-token`.

Cada fila del panel tiene un enlace `abrir terminal`. La página `/terminal`
usa xterm.js vendorizado, se conecta por WebSocket al PTY, reconecta con
snapshot, y muestra `sólo lectura` cuando corresponde. La CSP sigue estricta:
no hay scripts inline ni recursos externos. `/workspace` es la única excepción
en estilos: permite `style-src 'unsafe-inline'` porque la geometría de las capas
se aplica dinámicamente; los scripts siguen en `'self'`.

`/workspace` suma una terminal base y hasta 6 capas flotantes (mover, redimensionar, apilar, minimizar, zoom con `Esc`). La disposición vive sólo en `localStorage["harpe.workspace.v1"]`; el servidor no escribe archivos. Los límites de WebSocket son **8 conexiones totales y 2 por sesión**: al superarlos la capa queda en `sin conexión` con `límite de conexiones (8)` y `reintentar`. Sin `--allow-resize` el PTY conserva su tamaño aunque xterm se ajuste localmente.

### Comandos guardados

Los comandos se guardan en `.harpe/commands.json` y se administran por CLI; la
página sólo los lee y los envía con confirmación.

```powershell
harpe commands add --id tests --name "Correr tests" `
  --command "cargo test {filtro}" --var filtro=web
harpe commands list
harpe commands show tests
harpe commands remove tests
```

En `/terminal`, la sección `comandos` abre un formulario con las variables
(`{filtro}`), pide confirmación y envía el texto al PTY. Requiere `--allow-input`;
el render ocurre en el servidor y un comando inválido no corta la terminal.
Ver `docs/decisions/0158`.

### Workspace con capas flotantes

`/workspace` abre una terminal base y capas flotantes encima, al estilo Rex. Cada
capa es una terminal real, con su sesión, y se puede mover, redimensionar,
apilar, minimizar y hacer zoom.

- La disposición se guarda en el **`localStorage` del navegador** (no escribe
  archivos) y se restaura al recargar. Es de ese navegador, no del proyecto.
- Hasta 6 capas; el tope de conexiones WebSocket es 8 en total y 2 por sesión.
- `--allow-input` y `--allow-resize` valen para la base y todas las capas.
- Los comandos guardados se envían a la capa enfocada, con la misma confirmación.
- En móvil las capas se apilan como hojas, con un selector.
- `/terminal` sigue siendo la terminal de una sola sesión.

Ver `docs/decisions/0159`.

### Configuración en la web

`/config` edita los archivos de `.harpe` desde el navegador, con escritura
explícita y validada:

```powershell
.\target\release\harpe.exe serve --allow-write
```

- Archivos: `profile`, `providers`, `review`, `checks`, `commands`, `workflow` y
  `bots` (allowlist cerrada).
- Sin `--allow-write`, la página es de sólo lectura.
- El servidor valida el esquema **antes** de escribir, rechaza secretos, hace
  backup y escribe de forma atómica; `Origin` y token son obligatorios en `PUT`.
- `/api/state` sólo muestra `{name, exists, valid}`; el contenido se lee por
  `GET /api/config/<name>`.
- El editor es JSON con validación de sintaxis local y de esquema en el servidor;
  no hay autoguardado.
- `workflow.json` ajusta seis gates y las etiquetas/comandos del flujo sin
  cambiar las reglas; `ack_required:false` se muestra como `acuse: no exigido`
  en `/config` y en `e`.
- `bots.json` declara bots (id, nombre, rol, comando, cwd, provider y memoria);
  con `--allow-start`, `/config` los lista y `iniciar` crea una sesión real que
  se abre en `/terminal`. Sin shell, sin worktree y sin autoarranque.

Ver `docs/decisions/0160`, `docs/decisions/0161` y `docs/decisions/0162`.

### Verificación web (`harpe browser`)

La CLI puede navegar una página real con Edge/Chrome headless por CDP y dejar
evidencia:

```powershell
harpe browser check --url http://127.0.0.1:8080/ --expect-selector "#form" --screenshot --json
harpe browser list
```

- Un navegador por check, en un perfil temporal; se cierra siempre.
- Recoge consola, excepciones, red y expectativas (`--expect-selector`,
  `--expect-text`, `--expect-visible`, `--expect-hidden`, `--expect-title`,
  `--status`); también interactúa con `--click`, `--press`, `--click-after` y
  `--click-at <x,y>`.
  Las esperas `--wait-selector`/`--wait-text` corren antes de interactuar;
  `--wait-after-selector`/`--wait-after-text` corren después de las teclas y
  antes de `--click-after` (un resultado que sólo existe tras tipear). Cada
  espera deja su fila (`wait-selector`, `wait-text`, `wait-after-selector`,
  `wait-after-text`) y un fallo se reporta.
  `--click-at` es repetible y hace un clic con puntero real en coordenadas del
  viewport (`x,y`, dos números finitos ≥0 separados por coma; espacios tolerados;
  uno inválido sale con código 2 y `click-at inválido: …`). Corre después de
  `--click-after` y antes de `--wait-ms`, deja la fila `click-at` (`value`
  `"x,y"`, `ok`) y, si falla, anota `click-at: no se pudo pulsar x,y` sin abortar
  el resto; sirve, por ejemplo, para clicar el overlay de un modal.
  La navegación es interna: si `Page.navigate` vence su timeout de 10 s se
  reintenta una vez (con al menos 1 s de presupuesto), y si
  `Page.loadEventFired` tarda se espera en tramos de 2 s con un fallback a
  `document.readyState === "complete"`. El reintento y el fallback quedan como
  notas en `problems`; la evidencia (`harpe-evidence-browser/v1`) no cambia.
  Exit `0` si está ok, `1` si falla, `2` si no se puede verificar.
- Sólo `http(s)`; `http` fuera de loopback requiere `--allow-http`.
- Evidencia JSON (+PNG) en `.harpe/evidence/browser/`, sin cookies, cabeceras,
  cuerpos ni query strings; `--candidate` la ata al diff y la marca `stale` si
  cambió.
- Un 404 de `/favicon.ico` no cuenta como fallo; otros recursos 404 sí.
- La página `/browser` lista la evidencia y abre el JSON y el PNG; es de **sólo
  lectura** y no lanza checks. En el mux, `e` muestra la última evidencia del
  panel sólo si coincide con su candidato.

Ver `docs/decisions/0163` y `docs/decisions/0164`.

La página muestra `estado · panel · flujo · siguiente · diff · routing · ack`,
cuenta los pendientes y se adapta a móvil:

- **diff** resume el worktree del panel con git: `+42 −7 · 3 archivos`, no
  rastreados y truncado. No expone parches ni rutas.
- **routing** sugiere worker o reviewer con el proveedor declarado, sin endpoint
  ni llamada al modelo.
- **bandeja** lista permiso, error y cierre de delegados con `hace Ns`, calculado
  desde que el servidor lo vio; no incluye las colas del mux.
- **avisos** de escritorio opt-in (botón `avisos` en la cabecera, apagado por
  defecto): filas nuevas de la bandeja, cambios en el PR del proyecto —checks,
  conteo, revisión, PR que aparece o se cierra— e issues recientes —alta, cierre
  y reapertura—, con un cooldown de 10 s compartido entre bandeja, PR e issues.
  Los de PR dicen `proyecto · PR #n · checks · revisión` y los de issue
  `proyecto · issue #n · nuevo|cerró|reabrió`; la ventana es de cinco issues
  recientes por proyecto, con memoria de 200 vistos y sin títulos ni fechas. La
  cola vive en `/avisos.js` y se prueba sin navegador con
  `node scripts/avisos-queue.mjs` (54 casos).
- **GitHub** muestra `PR #n · checks · revisión` en la cabecera y en cada
  proyecto, o `sin PR`/`(borrador)`, y en la columna derecha las listas de PRs e
  issues con enlace y un botón `detalle` por PR y por issue; requiere
  `--allow-github` y una sesión de `gh`. Sin el flag queda la nota `github: off`.

No expone rutas del proyecto, la URL del remoto, snapshot ni última línea, y no
corre git en cada poll: el resumen se cachea 5 s. Ver `docs/decisions/0155` y
`docs/decisions/0156`.

### Buscar en la home

La caja de búsqueda del árbol busca en el proyecto activo (o en el único que
haya): `Enter` busca con 2+ caracteres y `Esc` limpia. Al editar el texto después
de buscar, los resultados o el «buscando…» se ocultan en el acto y la respuesta
en vuelo se descarta; un cambio de proyecto invalida y limpia igual. Una
respuesta que llega tarde no pinta si el proyecto o el texto ya cambiaron, y dos
`Enter` seguidos dejan ganar al último. `↓` pasa el foco a la lista de
resultados. Ver `docs/decisions/0199`.

### PRs e issues en la home

Con `--allow-github` y una sesión de `gh`, la columna derecha (pestaña
evidencia) suma un bloque «PRs e issues» con lo abierto del proyecto activo —si
no hay activo y hay uno solo, ése; si no, de todos—: primero hasta cinco PRs y
después hasta cinco issues, como `PR #12 título` e `issue #40 título`; un PR en
borrador dice `PR #9 (borrador) título`. El enlace
abre GitHub en otra pestaña (`target="_blank"` y `rel="noopener noreferrer"`) y
sólo se crea si la URL es `https://github.com/…`; una URL de otro host o ausente
se muestra como texto. Con las listas vacías dice `sin PRs ni issues abiertos`.

Los totales `pulls_total`/`issues_total` y los `*_truncated` dicen cuánto queda
fuera de las cinco filas: el bloque anota `<proyecto>: issues <n> de <total>` o
`<proyecto>: PRs <n> de <total>` sólo para la lista recortada, como notas
independientes (si falla la conexión de issues no se anota su recorte, pero el
de PRs sí) y unidas con ` · `. Si falla sólo la conexión de issues, la fila
conserva el PR y el bloque anota `<proyecto>: issues <estado>` con `issues`
vacío; el reporte queda `partial`. Los títulos se recortan a 120 caracteres y
las URLs a 512; sin notas, la nota del bloque queda oculta.

Cada fila `ok` suma `issues_recent`: hasta cinco issues recientes del proyecto
(los más nuevos por `UPDATED_AT`) con `number`, `state` (`OPEN`/`CLOSED`),
`createdAt`, `closedAt` y `updatedAt` saneados —sin títulos—, que es la ventana
de los avisos de issue. Es aditivo: en un reporte que no es `ok` o si el alias
falta es `[]`, y un error bajo `issuesRecent` degrada igual que uno de `issues`
(`issues_error`, `issues` e `issues_recent` vacíos, `partial`).

El bloque no se repinta en el poll de 5 s: se actualiza con `r` (que fuerza
`?refresh=1`) y al cambiar de proyecto, con guarda de firma para no perder el
foco. La respuesta sigue siendo una sola llamada por refresh, con caché de 60 s
y presupuesto de 4,2 s (4,0 s para `gh`), y el tope de ocho proyectos no cambia.
Límite de 8+ proyectos: el batch se midió en `2,87 s (7 ok, 1 deadline)`, `3,22 s (8 ok)` y
`3,23 s (7 ok, 1 deadline)`. Los `deadline` fueron de una fila por el sondeo de remoto de
300 ms por repo, no por el techo: 4,2 s sigue siendo el límite del proceso completo (si una
corrida lo pasa, la fila restante queda `deadline` y el reporte `partial`).

A 390 px el bloque se oculta con bandeja y tareas; en la pestaña evidencia sigue
visible. Ver `docs/decisions/0196`.

### Detalle de un PR

Cada PR del bloque tiene un botón `detalle` además del enlace a GitHub. El botón
pide `GET /api/github/pull?project=<id>&number=<n>` (`harpe-github-pull/v1`) y
abre un modal con «cargando…», el estado, la revisión, el borrador, el
`mergeable`, la rama, los checks (hasta 20, con nombre, estado y, si es de
GitHub, el nombre como enlace a sus detalles) y una nota si están recortados.
Se cierra con `cerrar`, `Esc` o un clic afuera; el poll de 5 s no lo pisa y a
390 px el texto largo envuelve y la caja scrollea. Al final suma los comentarios
de conversación (ver «Comentarios en los modales»).

Cada ítem de `checks.items` es `{name, state, url}`: `url` es string o `null` y
sale de `detailsUrl` (CheckRun) o `targetUrl` (StatusContext, como fallback),
sólo si es `https://github.com/` de hasta 512 bytes y sin controles. El nombre
del check es un enlace (`target="_blank"` y `rel="noopener noreferrer"`, color
accent) cuando `url` empieza con `https://github.com/`; una URL externa, `http`,
demasiado larga, con controles o ausente queda texto plano. Sin `workflowName`,
fechas ni logs dentro de Harpe. Ver `docs/decisions/0205`.

El detalle es bajo demanda: un `gh pr view` por clic (~700 ms medido), con
presupuesto propio de 3 s (se mata y se reap) y caché de 30 s por PR, que también
guarda los fallos. `project` sale de los proyectos del `serve` y `number` va de 1
a 1.000.000. Necesita el token del panel y `--allow-github`: sin el flag responde
`gated:true` y no invoca a `gh`. Los estados incluyen `sin PR` para un PR que se
cerró o renombró entre la lista y el clic. Sólo `github.com`; sin `detailsUrl`
del PR ni stderr. Dos clics seguidos dejan ganar al último: una respuesta que
llega tarde no pisa el modal abierto ni el que se cerró. Ver
`docs/decisions/0197` y `docs/decisions/0200`.

### Detalle de un issue

Cada issue del bloque tiene un botón `detalle` además del enlace a GitHub. El
botón pide `GET /api/github/issue?project=<id>&number=<n>`
(`harpe-github-issue/v1`) y abre un modal propio con «cargando…»: estado y
motivo (`completado`, `no planificado`, `reabierto`), `por <autor>`, título,
`etiquetas: …`, enlace a GitHub sólo si la URL es de `https://github.com/`, y el
cuerpo como texto plano —HTML o Markdown se ven literales— o `sin cuerpo`, con
las notas si el cuerpo o las etiquetas están recortados. Si no hay issue, el
modal muestra la palabra del estado (`sin issue`, `deadline`, `gated`, …). Al
final suma los comentarios (ver «Comentarios en los modales»).

Se cierra con botón, `Esc` o un clic afuera; el poll de 5 s no lo toca. Igual
que el detalle de PR: un `gh issue view` por clic, presupuesto de 3 s (se mata y
se reap) y caché de 30 s por issue, que también guarda los fallos. Necesita el
token del panel y `--allow-github`; sin el flag responde `gated:true` y no invoca
a `gh`. Sólo se devuelven etiquetas (hasta 10), autor (40), título (120) y cuerpo
(2000 caracteres; `\n` y `\t` se conservan y el resto de los controles pasa a
espacio); un cuerpo enorme que haga que `gh` pase de 1 MiB de salida da `error`.
Un PR no es un issue: si la URL tiene el segmento `/pull/<n>`, la respuesta es
`sin issue`. Ver `docs/decisions/0200`.

### Comentarios en los modales

Los modales de issue y de PR muestran al final los últimos cinco comentarios de
conversación, en texto plano, bajo `comentarios (<n> de <total>)`: autor
enlazado a GitHub si la URL es de `github.com` (o `ghost` si falta), marcas
`· minimizado` y `· recortado`, y el cuerpo literal o `sin texto`. Vacío:
`sin comentarios` (issue) o `sin comentarios de conversación` (PR); si hay más
de cinco, `comentarios recortados; abrir en GitHub para ver más`. En un PR son
sólo comentarios de conversación: no entran reviews ni comentarios inline.

La respuesta del detalle suma el campo aditivo `comments` (`null` si el reporte
no es `ok`; si no, `{state, total, truncated, items}` con hasta cinco ítems
`{author, body, bodyTruncated, minimized, url}`): cuerpo ≤1000 caracteres
(`\n` y `\t` se conservan; el resto de los controles pasa a espacio), autor
≤40, URL sólo `https://github.com/` ≤512, sin fecha y sin HTML interpretado.
`harpe-github-pull/v1` y `harpe-github-issue/v1` no cambian.

La consulta es una GraphQL acotada `comments(last: 5)` con `totalCount` que corre
en paralelo al `gh pr/issue view` bajo el mismo presupuesto de 3 s y la misma
caché de 30 s (fallos incluidos): un clic paga las dos llamadas y el segundo no
lanza ninguna. Si sólo fallan los comentarios, el issue o el PR se muestran
iguales y el bloque dice `comentarios: <palabra>` (`sin gh`, `sin sesión`,
`sin permiso`, `rate`, `deadline`, `error`); gate, número inválido, proyecto
desconocido, `sin repo` y `sin remoto` no lanzan la consulta. Ver
`docs/decisions/0202`.

## Memoria de proyecto

El flujo propio arranca con decisiones, convenciones y aprendizajes guardados
como Markdown en el repo:

```powershell
.\target\release\harpe.exe memory init
.\target\release\harpe.exe memory add --title "Usar sysinfo" --kind decision --why "medir el arbol de procesos" --tag rust --body "El daemon muestrea una vez por segundo."
.\target\release\harpe.exe memory search sysinfo
.\target\release\harpe.exe memory show <id>
.\target\release\harpe.exe memory context --limit 10
```

Por defecto usa `.harpe/memory` relativo al directorio actual; `--dir` lo cambia.
Cada entrada es un `.md` con fecha, motivo, tipo y etiquetas: se puede editar a
mano y el CLI lo ve sin reconstruir índices; en PowerShell 5.1, `Set-Content
-Encoding UTF8` añade un BOM que el parser acepta. `add` y `search` devuelven JSON,
`show` imprime el Markdown exacto y `context` da un resumen corto y acotado,
listo para pegar en un agente. Hay topes por entrada y un filtro conservador
que rechaza secretos evidentes; no es una garantía, así que no pegues
credenciales. El resumen no se inyecta automáticamente: hay que pedirlo al
crear la sesión. Ver `docs/decisions/0015`.

Para inyectarlo al crear una sesión, usa `--memory-dir`:

```powershell
harpe server new --memory-dir .harpe/memory -- opencode
harpe server new --memory-dir .harpe/memory -- cmd.exe /c "echo @harpe-memory@"
harpe mux --memory-dir .harpe/memory
```

La última forma aplica el mismo resumen a las sesiones creadas con `n` desde el
picker del mux; los límites salen del perfil efectivo (`profile.json`) o de los
valores por defecto. `harpe server new` y el picker comparten la inyección:
OpenCode recibe `--prompt` y cualquier otro comando usa el placeholder. El
formulario muestra un resumen de sólo lectura, por ejemplo
`memoria: 1 entrada · 119/1200 caracteres · se inyectará`, sin títulos, cuerpos
ni rutas. Ver `docs/decisions/0085`.

Con OpenCode se añade `--prompt`; si ya habías puesto `--prompt`, el resumen se
antepone sin borrar tu texto. Con cualquier otro comando, coloca
`@harpe-memory@` donde quieras el resumen (también funciona dentro de un
argumento). El prompt lleva un rótulo que lo marca como dato, no como
instrucción, y `--memory-limit` / `--memory-max-chars` lo acotan. No se escribe
`AGENTS.md`, no se instalan hooks y no se toca configuración global; el daemon
sigue sin cambios. `opencode run` no acepta `--prompt` en V2.4.1: usa el
placeholder. Ver `docs/decisions/0016`.

### Tareas proporcionales

```powershell
harpe tasks init
harpe tasks plan --title 'Corregir un typo' --spec 'Cambiar Colour por Color.'
harpe tasks plan --title 'Migrar el esquema' --understanding unclear `
    --risk high --resumable false --spec-file spec.md
harpe tasks list
harpe tasks show <id>
harpe tasks update <id> --advance 'probé la migración' --pending 'falta el rollback'
harpe tasks prompt <id>
```

Una tarea es chica si se entiende, tiene riesgo bajo y se puede retomar desde
el diff: corre directo y **no crea ningún archivo**. Si algo de eso falla, es
grande y genera un único `.md` en `.harpe/tasks` con la especificación, el
avance y lo pendiente. El handoff no parafrasea la especificación: apunta al
archivo con `harpe tasks prompt <id>`. Los archivos se editan a mano sin índice
y se pueden mover con `--dir`. No hay daemon, hooks ni configuración global;
ver `docs/decisions/0017`.

### Recibos de checks

Crea `.harpe/checks.json` en el repo:

```json
{
  "checks": [
    { "name": "tests", "command": ["cargo", "test", "--workspace"] }
  ],
  "findings": ["error[", "FAILED"]
}
```

```powershell
harpe receipts check
harpe receipts list
harpe receipts show <id>
```

`check` congela el candidato con SHA-256 de los archivos cambiados (de `git
diff` y los no versionados, más `--path`), corre cada check y escribe un JSON en
`.harpe/receipts` con hash, veredicto, contadores, salida acotada y hallazgos.
Un check que falla no detiene a los demás; un programa que no arranca falla
antes de escribir. El recibo es informativo: nadie commitea, pushea ni aprueba
por vos. `--dir`, `--repo`, `--config` y `--path` permiten mover o apagar cada
pieza. Ver `docs/decisions/0018`.

### Estados derivados

`harpe agents` muestra en el detalle un `flujo: <estado> (<regla>)`: `trabajando`,
`verificando`, `listo` o `necesita decisión`. El motor decide desde los archivos
de tareas y recibos más el estado del PTY, sin preguntarle al modelo. Una línea
`decisión:` en `## Pendiente` o un recibo fallido dispara la misma notificación
que un permiso pendiente, una sola vez hasta que deje de estar pendiente.

```powershell
harpe agents --workflow-dir .harpe --repo .
harpe workflow state                 # solo lectura, imprime JSON
harpe workflow state --dir otra/raiz
harpe workflow state --panel abc123  # aplica el perfil de ese panel
```

Sin directorios `.harpe/tasks` ni `.harpe/receipts` el flujo queda en
`trabajando` y no notifica nada. El perfil activo puede ocultar la evidencia de
archivos, pero nunca el estado del PTY: un permiso pendiente sigue avisando.
La revisión por niveles también aparece en el detalle (`revisión: ...`) y en la
fila (`rev:<nivel>`), derivada del repo con `--repo`; no dispara notificaciones.
No hay daemon, protocolo ni configuración global nuevos; ver `docs/decisions/0019`,
`docs/decisions/0024` y `docs/decisions/0026`.

El mismo estado se convierte en **un único paso válido** con `harpe workflow
next`: `necesita decisión → decidir`, `verificando → verificar`, `listo →
entregar`, `trabajando → continuar`. Es de sólo lectura: imprime una sugerencia
acotada, marca el contenido del repo como dato y no ejecuta nada (`automatic:
false`). `decidir` y `entregar` se marcan como decisión humana.

```powershell
harpe workflow next                   # imprime el paso, sin escribir ni lanzar
harpe workflow next --panel abc123    # respeta el perfil del panel
```

Ese paso y el valor local de la delegación se empaquetan en un bloque listo para
pegar: `harpe workflow handoff` imprime estado, regla, paso y números del audit
(archivos, bytes, medidos, pendientes y proporción). `--text` imprime sólo el
bloque; nada se escribe, se lanza ni se decide (`automatic: false`). No se copian
rutas, notas ni tokens del audit. Ver `docs/decisions/0035`.

```powershell
harpe workflow handoff                       # JSON acotado, de sólo lectura
harpe workflow handoff --panel abc123 --text  # bloque para pegar en un panel
```

`harpe workflow prompt` reúne en un solo bloque el paso, el valor de la
delegación, la traza y las anotaciones de la barra lateral. Marca el repo como
dato, mantiene `automatic: false` y hereda la decisión humana del paso. No se
copian notas, lentes, rutas, tokens ni hashes completos; un error se nombra como
`error acotado`. El bloque mide 4000 caracteres como máximo y `--text` imprime
sólo el texto para pegar. Ver `docs/decisions/0039`.

```powershell
harpe workflow prompt                       # JSON acotado, de sólo lectura
harpe workflow prompt --panel abc123 --text  # bloque compuesto para pegar
```

Ese mismo paso aparece donde ya se supervisa: el detalle de `harpe agents`
añade `paso: <etiqueta>` (con `(decisión humana)` en `decidir` y `entregar`) y
cada título del mux termina en `p:<paso>`. En `--plain` el marker desaparece
junto con el icono del detector; un panel `off` cae a `p:continuar`. Nada se
ejecuta ni se escribe. Ver `docs/decisions/0031` y `docs/decisions/0032`.

### Flujo ODD/RDD en el mux

`Prefijo+e` abre `flujo · <workspace>/<tab>`: una fila por panel del tab activo
con el estado, `siguiente: <paso> (<tipo>)`, la regla que lo produjo y la marca
`humana`; el detalle suma tareas abiertas, decisión pendiente, último recibo,
agente y perfil, y recorta el bloque a tres líneas. `y` copia el bloque completo
—encabezado `harpe-workflow-next/v1` y prompt acotado a 600 caracteres—, `r`
refresca y `Esc` cierra. En 80 columnas o más se ve el tipo; en angosto se
conserva la regla y `!`. Un panel `off` muestra `sin paso (perfil off)` y una
sesión cerrada conserva su último paso. Es de sólo lectura: no ejecuta, no
escribe y no llama a un modelo. Ver `docs/decisions/0149`.

### Proveedor local declarado

`.harpe/providers.json` (`schema: harpe-providers/v1`) declara el motor, el
modelo y un endpoint opcional por panel, sin tocar `.harpe/profile.json`:

```json
{
  "schema": "harpe-providers/v1",
  "default": {
    "kind": "ollama",
    "model": "qwen2.5-coder",
    "endpoint": "127.0.0.1:11434"
  },
  "panels": {
    "3f9a1c02": {
      "kind": "vllm",
      "model": "coder",
      "endpoint": "http://192.168.1.5:8000"
    }
  }
}
```

Sólo se aceptan `kind`, `model` y `endpoint`; `kind` y `model` son obligatorios.
Un campo extra (`label`, `api_key`, `token`) da `campo no permitido` y un secreto
en un campo permitido da `parece un secreto`, por entrada y sin repetir el valor.
El id completo gana sobre el id8 exacto; dos id8 en colisión dan `id8 ambiguo`
salvo que haya un `default` válido, que gana. Sin archivo el estado es `sin
declarar`; un JSON roto o un schema distinto dan `proveedor inválido: json` o
`proveedor inválido: schema`, sin reescribir nada.

`e` añade al detalle `proveedor: <kind>/<model>` con la clase y, en ancho, el
endpoint entre paréntesis, cerrando en `declarado`; en angosto omite el
endpoint. `K` muestra una nota con el endpoint y anota `(sin scheme)` si falta.
Las clases se calculan sin red:
`loopback`, `lan`, `remoto`, `hostname sin resolver`, `no utilizable` y `sin
endpoint`; nombran la clase, no la privacidad. `declarado` no verifica nada:
Harpe no llama al endpoint, no arranca agentes, no inyecta entorno, no cambia el
modelo y no mide latencia ni tokens. Se lee una vez al arrancar el mux. Ver
`docs/decisions/0150`.

### RDD: congelar y acusar

`harpe review freeze --approve` congela el candidato actual en
`.harpe/reviews/<candidate>.json` (`harpe-review-freeze/v1`) con nivel, lentes,
checks, archivos, rutas y fecha UTC. Sin `--approve` no escribe; con HEAD limpio
o sólo archivos operativos falla con
`HEAD limpio: no hay candidato que congelar`. Es content-addressed: el mismo
candidato reescribe el mismo archivo con backup y otro diff crea otro archivo.

`harpe review ack --candidate <sha> --approve` escribe
`.harpe/reviews/<sha>.ack.json` (`harpe-review-ack/v1`) con `human: true`, nivel,
conteos y una nota opcional de 200 caracteres como máximo. Exige el freeze y que
el hash siga siendo el candidato actual; un acuse copiado a otro hash se ignora.
`--findings` usa `count,high,medium,low`; sin él, todo queda en 0.

El binding ata el recibo y el acuse al candidato actual: un recibo de otro diff
es `evidence-stale` y deja `verificando`; sin recibo es `evidence-missing`; un
recibo `ok` sin tareas abiertas ni acuse da `necesita decisión` con el paso
`acusar`; con acuse, `listo`. `listo` exige acuse también en el nivel pasivo, y
un recibo de otro diff no vale. `.harpe/`, `.harpe-delegation.md` y
`.harpe-annotations.md` nunca son candidatos, ni siquiera con `--path`.

El cockpit ata el candidato a cada panel: `e` muestra
`candidato: <hash8> · revisión: <nivel> · lentes: N · acuse: <estado>`. En ancho
entra todo; en angosto pierde lentes y acorta el hash antes que el acuse, que
nunca se recorta. `y` copia `harpe review freeze --approve` si falta el freeze,
`harpe review ack --candidate <hash> --approve` si falta el acuse, o el bloque
del paso; no ejecuta nada. `P` compone con el candidato y las anotaciones del
worktree del panel.

Los artefactos son del proyecto: freeze, acuse y recibos viven en su `.harpe`, no
en el worktree. Para un delegado, corré `review freeze` y `review ack` desde la
raíz del proyecto con `--repo <worktree>` (o con `--dir <proyecto>/.harpe`); el
worktree sólo aporta los bytes. Un `.harpe` local del worktree no lo ve el mux.
El tab activo exige acuse; uno oculto no hasta activarse. Nada commitea, pushea,
corre checks ni llama a un modelo. Ver `docs/decisions/0151` y
`docs/decisions/0152`.

### Routing proporcional

`harpe-providers/v2` agrega `roles.worker` y `roles.reviewer`, cada uno con los
mismos campos que una entrada (`kind`, `model`, `endpoint`). v1 sigue siendo
válido; un v2 sin `roles` también. `worker` resuelve panel → `roles.worker` →
`default`; `reviewer` usa sólo `roles.reviewer`, no hereda el default y avisa si
su `kind`, `model` y `endpoint` coinciden con los del worker.

La tabla es determinista: alto → reviewer; medio + grande → reviewer; medio +
chica o sin dato → worker; pasivo → worker; sin nivel + grande → reviewer; sin
nivel + chica o sin dato → worker. El tamaño sale de la tarea del audit
(`apply`/`launch`) o de la única tarea abierta del proyecto; con varias dice
`sin dato (N tareas abiertas)`.

`e` agrega `routing: <rol> · <kind>/<model> · <nivel/tamaño>` después de RDD; en
ancho incluye la clase y el endpoint. Es una sugerencia: no ejecuta el paso, no
llama al modelo y no cambia `workflow next`, `y` ni `K`. Un perfil `off` no
muestra la línea. Ver `docs/decisions/0153`.

### Instrucciones por agente

Biblioteca de `.md` en `.harpe/instructions`, cargada por contexto y con un
bloque delimitado que se escribe en el archivo que lee el agente:

```powershell
harpe instructions init
harpe instructions add --title 'Convenciones de Rust' --why 'Sobrevive entre sesiones' `
    --context rust --body 'Usa cargo fmt antes de cerrar.'
harpe instructions list
harpe instructions show <id>
harpe instructions render --context rust
harpe instructions install --context rust              # dry run: sólo imprime
harpe instructions install --context rust --apply      # OpenCode -> AGENTS.md
harpe instructions install --agent claude --file CLAUDE.md --context rust --apply
```

Sólo OpenCode V2 tiene convención verificada (`AGENTS.md`); cualquier otro
agente necesita `--file`. `install` no escribe nada sin `--apply`, detecta
bloques ajenos y rechaza reemplazar una edición a mano sin `--force`. No se
instalan hooks ni se toca configuración global. Ver `docs/decisions/0020`.

### Guardarraíles

`install` rechaza rutas sensibles (`.ssh`, `.git`, `.env`, claves, tokens) y
cualquier destino fuera del repo salvo confirmación explícita con
`--allow-outside`. Antes de sobrescribir un archivo existente deja una copia en
`<archivo>.harpe-backup`; la primera copia nunca se reemplaza.

```powershell
harpe guard rules                                             # denegaciones declaradas
harpe guard check --file AGENTS.md --file .ssh/config         # solo lectura, JSON
harpe guard --repo otra/raiz check --file ../fuera.md --allow-outside
```

El diagnóstico no crea ni borra archivos. Ver `docs/decisions/0021`.

Ese backup tiene camino de vuelta: `harpe guard undo` es un diagnóstico en
JSON hasta que se pasa `--approve`. Restaura los bytes del backup sin borrarlo,
así que se puede repetir, y sirve también si el archivo fue borrado. El informe
trae tamaño y SHA-256, nunca el contenido; las rutas sensibles siguen denegadas
aunque se use `--allow-outside`.

```powershell
harpe guard undo --file AGENTS.md                 # diagnóstico, sin escribir
harpe guard undo --file AGENTS.md --approve       # restaura desde el backup
```

Ver `docs/decisions/0033`.

### Límites del guard

El guard resuelve enlaces y junctions: una escritura que aterrizaría fuera del
repo se rechaza aunque el nombre parezca inocente, y `.env ` con espacio final
también. Las escrituras propias del mux (log crudo, relevo, anotaciones) pasan
por el guard; un `--profile-dir` fuera se rechaza. No es un sandbox: protege
escrituras accidentales, no a un proceso malicioso con los mismos permisos. El
filtro de secretos cubre texto propio, no el diff exportado, la salida cruda del
PTY ni los receipts. Ver `docs/decisions/0147`.

### Skills

Convención verificada para OpenCode V2: `.opencode/skills/<id>/SKILL.md` con
`name` y `description` en el frontmatter. Las fuentes son Markdown en
`.harpe/skills`; el cuerpo completo se carga bajo demanda con la herramienta
`skill`, y el registro queda separado del texto.

```powershell
harpe skills init
harpe skills add --title 'Revision: diff' --description 'Reviews a frozen change' `
    --why 'Sobrevive entre sesiones' --context rust --body 'Lee el diff completo.'
harpe skills list
harpe skills show <id>
harpe skills builtin                      # plan JSON de la skill de Harpe
harpe skills builtin --apply              # escribe .harpe/skills/harpe.md
harpe skills render <id>                  # SKILL.md exacto, sin escribir
harpe skills registry --context rust      # índice breve, sin cuerpos
harpe skills install --context rust       # plan JSON, sin escribir
harpe skills install --context rust --apply
```

Sólo OpenCode tiene raíz por defecto; otros agentes requieren `--dir`. La
instalación pasa por los guardarraíles y deja un `.harpe-backup` antes de
sobrescribir un `SKILL.md`. Ver `docs/decisions/0022`.

`harpe skills builtin [--apply]` publica una skill `harpe` de id fijo que enseña
a otro agente a listar sesiones, crear y cerrar, delegar con motivo y token,
consultar `workflow` y `tasks` y respetar los límites 3/3/2; `install --apply` la
deja en `.opencode/skills/harpe/SKILL.md` con sello y backup. Ver
`docs/decisions/0124`.

### Evidencia local

Hay cuatro tareas reales del flujo con dos brazos: sin flujo y con flujo. Cada
ronda corre aislada bajo `target/`, y la aceptación se carga sólo después de
ejecutar todos los brazos. Se miden milisegundos, pasos, bytes del handoff y
varianza con 7 rondas por brazo; no hay llamadas a modelo.

```powershell
.\bench\check.ps1                    # verifica el medidor con una tarea sintetica
.\bench\run.ps1 -Rounds 7            # escribe target/bench/results.json
```

El brazo `manual` de `safe-install` falla la aceptación porque escribe en
`.ssh/config`; el brazo `flow` la rechaza y deja el archivo intacto. En las
tareas chicas el flujo cuesta más tiempo y pasos, así que sigue siendo opcional.
Ver `docs/decisions/0023`.

### Perfiles de flujo

El flujo se puede elegir por proyecto y derivar por panel. Hay tres perfiles:
`minimo` (sin memoria ni archivos de flujo), `equilibrado` (5 entradas, 1200
caracteres; por defecto) y `riguroso` (10 entradas, 2000 caracteres). Todos
mantienen los guardarraíles activos.

```powershell
harpe profile show                       # plan efectivo y costo, en JSON
harpe profile show --panel abc123        # plan de un panel
harpe profile cost                       # sólo archivos y bytes, en JSON
harpe profile set minimo --repo .        # escribe .harpe/profile.json con backup
harpe profile panel abc123 off --repo .  # deriva ese panel
harpe profile panel abc123 inherit --repo .
```

El archivo es editable a mano y usa `schema: harpe-profile/v1`. `harpe profile
show` incluye la pieza `review` en la tabla; `minimo` y `off` la apagan,
`equilibrado` y `riguroso` la encienden. `harpe agents` muestra `perfil`, `panel`
y `costo` en el detalle. `harpe mux --profile-dir
.harpe` añade `f:<perfil> <bytes>` a cada título; `Prefijo+f` alterna el panel
enfocado entre su modo normal y `off`, y recuerda el modo anterior durante la
sesión. `harpe server new --profile-dir .harpe --memory-dir .harpe/memory -- opencode`
aplica los límites del perfil; las banderas explícitas de memoria ganan sólo
cuando el perfil permite inyección. Los contadores leen archivos, no estiman
tokens ni tiempo. Sin daemon, protocolo, hooks ni configuración global;
ver `docs/decisions/0024`.

### Revisión por niveles

`harpe review` decide la profundidad de la revisión con un motor determinista:
no llama a un modelo, no corre checks, no commitea y no escribe archivos. Las
reglas viven en `.harpe/review.json` (`schema: harpe-review/v1`) y son
editables; sin el archivo se usan los seis factores de la sección 5.3 del
documento base (migraciones, autenticación, secretos, contratos, concurrencia y
ausencia de tests). El nivel más alto que dispare gana:

```powershell
harpe review rules                                     # reglas efectivas, JSON
harpe review classify --repo . --path src/auth.rs      # nivel y señales, JSON
harpe review plan --repo . --path src/auth.rs          # nivel, lentes y checks
harpe review prompt --repo . --path src/auth.rs        # texto acotado para un revisor
```

`pasivo` sólo nombra los checks automáticos, `medio` propone una lente y
`alto` propone dos con un revisor independiente, preferentemente otro modelo.
El candidato se congela con el mismo SHA-256 que usa `harpe receipts`. El
prompt marca el contenido del repo como dato, no como instrucción, y está
acotado. La persona decide si lo usa y con qué modelo; ver
`docs/decisions/0025`.

Los hallazgos de esa revisión pueden convertirse en un handoff para un panel
delegado. Se declaran en un JSON con `schema: harpe-review-findings/v1` y se
anotan contra el hash que `classify` congeló; un cambio posterior en los
archivos se rechaza. `--text` imprime sólo el handoff, listo para `--prompt` de
`harpe server delegate`. Nada se escribe, se lanza ni se decide:
`automatic: false` y `human_decision: true`.

```powershell
harpe review annotate --repo . --candidate <sha256> --findings hallazgos.json --path src/auth.rs
harpe review annotate --repo . --candidate <sha256> --findings hallazgos.json --task <id> --text > handoff.md
```

Ver `docs/decisions/0034`.

La misma evaluación se deriva en el cliente para `harpe agents` y `harpe
workflow state`: el detalle muestra nivel, lentes, señales y los primeros ocho
caracteres del hash, y la fila muestra `rev:<nivel>`. Se recalcula como máximo
cada cinco segundos, respeta el perfil del panel y nunca notifica ni cambia el
estado del flujo. Los errores en las reglas se muestran como texto acotado sin
ocultar el PTY; ver `docs/decisions/0026`.

Los hallazgos declarados también aparecen en la barra lateral: `harpe agents`
añade `a:<n>` a la fila y `anotaciones: <n> hallazgos · <a> alto · <m> medio ·
<b> bajo · <hash>` al detalle, y cada título del mux termina en `a:<n>`. Se leen
de `.harpe/review-findings.json` con el mismo candidato congelado que `revisión`;
notas, lentes y rutas nunca cruzan. Respeta la pieza `review` del perfil (`minimo`
y `off` lo ocultan) y el marker desaparece en `--plain`. `harpe workflow state`
expone el mismo estado en la clave `annotations`. Nada se escribe ni se decide;
ver `docs/decisions/0037`.

El mux puede estrechar ese marcador a severidad alta con `--severity high`:
`a:<n>` cuenta sólo hallazgos `alto` y `medio`, sin mostrar los `bajo`. El valor
por defecto (`--severity all`) sigue contando todos. Esta vista cambia los
markers del mux —el título del panel y la fila del picker—; `harpe agents`,
`harpe workflow state`, el perfil y el archivo de hallazgos conservan los tres
niveles. En `--plain` el marcador sigue oculto y un panel `off` sigue sin leer
anotaciones. Ver `docs/decisions/0040` y `docs/decisions/0066`.

```powershell
harpe mux --severity high    # a:<n> cuenta alto + medio
harpe mux                    # como --severity all
```

La traza de delegaciones también aparece en la barra lateral: `harpe agents`
añade `d:<n>` a la fila y `delegación: <n> eventos · ...` al detalle, y cada
título del mux termina en `d:<n>`. Se reutiliza el lector de `harpe delegate
trace` sobre `.harpe/delegations.jsonl`: cuentan acciones y veredictos, pero
notas, tokens, worktrees y hashes nunca cruzan. Respeta la pieza `notices` del
perfil y el marcador desaparece en `--plain`. `harpe workflow state` expone el
mismo estado en la clave `trace`. No se lanza ni se cierra ningún panel; ver
`docs/decisions/0038`.

### Delegación con motivo

`harpe delegate` sólo ofrece otro agente cuando hay un motivo nombrable:
`explorar` código desconocido, escribir en paralelo sobre archivos disjuntos o
`verificar` de forma independiente un cambio de alto riesgo. Si no hay motivo,
falla con un mensaje accionable. El candidato se congela con el mismo SHA-256
de `harpe receipts` y el costo se muestra en archivos y bytes, no en tokens ni
tiempo.

```powershell
harpe delegate reasons                                 # motivos y condiciones, JSON
harpe delegate plan --task <id>                        # plan acotado, sin escribir
harpe delegate plan --path <ruta>                      # candidato: sólo esa ruta, sin ampliar
harpe delegate prompt --task <id>                      # handoff que apunta al documento
harpe delegate check --task <id>                       # destino, límites y guardarraíles
harpe delegate apply --task <id> --approve             # crea worktree y prompt
harpe delegate apply --task <id> --approve --no-candidate  # vacío explícito: HEAD limpio
harpe delegate remove --worktree <ruta> --approve      # retira el worktree
```

Sin `--path`, `plan`, `prompt`, `check` y `apply` congelan el candidato real: el
diff contra `HEAD` más los archivos no rastreados, descartando `.harpe/` y
`.harpe-delegation.md`, la misma regla que el formulario del picker. `--path`
manda y no se amplía. `--no-candidate` pide de forma explícita el candidato
vacío (`HEAD` limpio) y no se combina con `--path`. Un repo limpio sigue siendo
exploratorio (`0 archivos · 0 B`, sin error). `apply` escribe en el worktree su
propio `.harpe-delegation.md`, que es el handoff y no un archivo del candidato.
Ver `docs/decisions/0090`.

En el formulario del picker, la selección de rutas es lo que se hashea, confirma
y copia (`0087`), y un archivo desmarcado no viaja al worktree; el default de la
CLI (`0090`) no cambia. Ver `docs/decisions/0093`.

`--task` con un id que no existe ahora falla con
`la tarea <id> no existe en <dir>/tasks`, en vez de mandar un handoff sin
documento. Ver `docs/decisions/0094`.

El formulario del picker también puede lanzar el mismo candidato a dos o tres
agentes en worktrees hermanos; el detalle está en la sección del picker y en
`docs/decisions/0123`.

El worktree se crea como hermano del repo, nunca dentro salvo `--allow-inside`
(con aviso de confusión), y pasa por los guardarraíles: las rutas sensibles se
rechazan. `plan`, `prompt`, `check` y `reasons` son de sólo lectura. `apply` y
`remove` exigen `--approve`, no sobrescriben destinos existentes y dejan una
línea en `.harpe/delegations.jsonl`. El prompt lee el documento de tarea en vez
de parafrasearlo, marca el contenido del repo como dato y está cortado en 4000
caracteres. No se crea ningún panel ni se llama a un modelo: `apply` imprime el
siguiente comando para que una persona decida; ver `docs/decisions/0027`.

Si `apply` falla después de crear el worktree (copiar, prompt o audit), lo
deshace y devuelve el error original, sin dejar una delegación a medias en el
audit; si el propio rollback falla, el error nombra la ruta y hay que borrarla a
mano. Ver `docs/decisions/0100`.

`delegate remove --approve` también limpia un residuo **vacío** sin `.git` si el
audit registra esa ruta (retiro a medias), sin borrado recursivo; un residuo con
contenido o sin audit se rechaza. Si el proceso que retenía el directorio acaba
de cerrarse, el primer intento puede fallar y la CLI limpia después. Ver
`docs/decisions/0099`.

`harpe delegate prune` lista las inscripciones huérfanas de git (un worktree
borrado a mano deja su administración): dry-run por defecto en JSON o `--text`,
marcando las auditadas por Harpe y las desconocidas. Con `--approve` poda
repo-wide y se niega si hay desconocidas salvo `--include-unknown`; nunca toca
un worktree vivo, no audita y no cambia `list`/`value`/`trace`. Si el directorio
todavía existe (`.git` borrado), usa `delegate remove` para el directorio. Ver
`docs/decisions/0103`.

```powershell
harpe delegate prune                              # dry-run, JSON
harpe delegate prune --text                       # dry-run listo para leer
harpe delegate prune --approve                    # poda lo auditado
harpe delegate prune --approve --include-unknown  # poda también lo ajeno
```

Desde el mux, `b` sobre una fila delegada abre `Retirar delegación` con id, el
programa y la ruta que el daemon borrará; tras `y`, pide `session.retire`, que
cierra el panel con su token y borra el worktree con el mismo motor que
`delegate remove`. Funciona también tras reiniciar el mux si el panel se adjuntó
con `--token`, y un fallo de borrado deja el panel cerrado con el aviso. Sólo
paneles delegados: un humano o un worktree ajeno no se tocan, y sin token el
cierre sigue pidiendo `--token`. La confirmación envuelve la ruta en varias
líneas dentro del mismo modal y el aviso superior marca el recorte con `…` (los
avisos con ruta conservan la cola). Ver `docs/decisions/0091`,
`docs/decisions/0092` y `docs/decisions/0096`.

### Panel delegado con token

`harpe server delegate` convierte ese worktree en un panel real: el daemon
lanza el PTY dentro del directorio aislado y devuelve una sola vez un token por
panel. Ese token no aparece en `session.list` ni en la auditoría, y se exige
para adjuntar, redimensionar, teclear y cerrar el panel. Lanzar, enviar teclas y
cerrar un panel ajeno requieren además `--approve`; las sesiones humanas siguen
usando el pipe local sin tokens.

```powershell
harpe server delegate --parent <id> --worktree <ruta> --repo <ruta> `
  --reason explorar --task <id> --candidate <sha> --prompt <archivo> `
  --approve -- cmd.exe /c opencode
harpe server delegate-send --id <id> --token <token> --approve --data 'texto'
harpe server attach <id> --token <token>
harpe server close <id> --token <token> --approve
harpe server retire <id> --token <token> --approve
```

El daemon comprueba el motivo, que el handoff esté acotado y llegue al comando,
el SHA-256 del candidato, los guardarraíles del worktree y los límites de dos
niveles y tres paneles por tarea. El mux acepta esos tokens con `--token
ID=TOKEN` y pide confirmación antes de teclear en un panel ajeno; ver
`docs/decisions/0028` y `docs/decisions/0029`.

`harpe server retire` cierra el panel y borra su worktree con el mismo motor que
`delegate remove`; el id es posicional, como en `server close`, y exige token y
`--approve`. `session.list` expone `repo` y `worktree` sólo para los paneles
delegados (los humanos los dan como `null`), sin token ni handoff. Ver
`docs/decisions/0096` y `docs/decisions/0097`.

### Valor de la delegación

Una persona puede cerrar el circuito con un veredicto acotado. Se guarda en el
mismo `.harpe/delegations.jsonl`, se atribuye al par `(worktree, candidato)` y
nunca se sobrescribe. `value` es de sólo lectura y cuenta delegaciones, paneles,
pendientes, medidas, proporción de aciertos y costo en archivos y bytes.

```powershell
harpe delegate outcome --worktree <ruta> --verdict valio `
  --note 'encontro la causa del fallo'
harpe delegate outcome --worktree <ruta> --verdict incierto --note 'a la espera'
harpe delegate value
```

Los veredictos son `valio`, `no_valio` e `incierto` (también se aceptan con
acento). La nota tiene un máximo de 200 caracteres y se rechaza si parece
contener un secreto; el error no la reproduce. `incierto` no entra en la
proporción. No se lanza ningún modelo ni se decide automáticamente; ver
`docs/decisions/0030`.

Las líneas `remove` no cuentan como delegación: no abren fila ni crean un motivo
`sin motivo`. `pending` sigue significando "sin veredicto", así que un veredicto
puede registrarse después de retirar. Ver `docs/decisions/0089`.

### Traza de una delegación

El mismo audit se puede leer como una línea de tiempo acotada. `trace` reconstruye
`apply`, `outcome` y `launch` en orden de escritura, con fecha, motivo, panel,
hash corto y costo; `remove` aparece como cierre. Sólo pasan campos declarados y
sanitizados: notas, tokens, rutas completas y hashes inválidos nunca cruzan al
informe. Las líneas ilegibles se cuentan, no se copian.

```powershell
harpe delegate trace                              # JSON con eventos y texto acotado
harpe delegate trace --worktree <ruta>            # sólo ese worktree
harpe delegate trace --candidate a1b2c3d4         # por prefijo del hash congelado
harpe delegate trace --text                       # bloque listo para pegar
```

Es de sólo lectura: no escribe, no crea paneles y no llama a un modelo. Ver
`docs/decisions/0036`.

### Inventario de delegaciones

`list` responde qué delegaciones siguen abiertas y devuelve la ruta completa que
vuelven a pedir `outcome` y `remove`. Una fila por par `(worktree, candidato)`
con worktree, candidato corto, motivo, fecha, archivos y bytes, paneles y estado:
`en curso`, `aplicada`, `con resultado`, `ausente` o `sin ruta`. Combina el audit
de las últimas 200 líneas con el disco (`is_dir()` y `.git`): un worktree
borrado a mano se ve `ausente`, sin interpretar `remove` como cierre. Ordena por
prioridad de estado, muestra hasta 40 filas y cuenta las `ocultas`. La ruta sólo
cruza si alguna línea `apply`/`launch` la aprobó y parece absoluta y sin
secretos; notas, tokens y tareas nunca aparecen.

```powershell
harpe delegate list                               # JSON harpe-delegate-list/v1
harpe delegate list --text                        # bloque listo para pegar
```

Es de sólo lectura: no crea worktrees, no lanza paneles y no escribe. Ver
`docs/decisions/0088`.

### Compatibilidad de versiones

`harpe compat` informa binario, protocolo, daemon (`none`, `legacy`, `version` o
`newer`) y los schemas de layout y ratios, sin escribir nada. `server.info` y
`ping` exponen `version` y `protocol`, y `session.list` sigue siendo un array para
los clientes viejos. El campo `declared` de cada sesión es aditivo (con
`serde(default)`): un daemon viejo lo omite y un cliente viejo lo ignora, así que
`protocol` sigue en 1. Un daemon más nuevo que la CLI avisa y no se usa; uno
anterior a `0.2.0` se acepta como legacy con aviso. Un `v2` de layout se rechaza
sin reescribir: no hay migración automática. Ver `docs/decisions/0148`.

## Scripts de prueba (Windows)

Todo lo anterior se puede hacer con `scripts/*.ps1` (compilan release si falta el
binario; `-Rebuild` fuerza la compilación). `scripts/check.ps1` corre además
`node scripts/avisos-queue.mjs`, el harness de 54 casos de la cola de avisos
de `/home` (bandeja, PR e issues; vive en
`crates/harpe-tui/src/serve/assets/avisos.js` y se sirve como `/avisos.js`),
así que necesita `node` en el PATH; en CI ya corre en los tres runners.

```powershell
.\scripts\check.ps1                         # tests + clippy + avisos + build release
.\scripts\smoke.ps1                         # verificación completa en pipe privado
.\scripts\start.ps1                         # daemon en background
.\scripts\new.ps1                           # sesión con opencode; guarda el id
.\scripts\attach.ps1                        # adjunta a la última sesión
.\scripts\agents.ps1                        # vista de agentes
.\scripts\mux.ps1                           # multiplexor de paneles
.\scripts\verify-mvp14.ps1                  # verificación interactiva en pipe privado
.\scripts\memory-check.ps1                  # memoria en archivos, de extremo a extremo
.\scripts\memory-inject-check.ps1           # inyección controlada en el arranque
.\scripts\memory-inject-live-check.ps1      # inyección con turno real de OpenCode (A/B)
.\scripts\tasks-check.ps1                   # tareas proporcionales, de extremo a extremo
.\scripts\receipts-check.ps1                # recibos de checks, de extremo a extremo
.\scripts\workflow-check.ps1                # estados derivados, de extremo a extremo
.\scripts\workflow-next-check.ps1           # próximo paso determinista, de extremo a extremo
.\scripts\workflow-handoff-check.ps1        # paso + valor de delegación, sin escribir
.\scripts\sidebar-step-check.ps1            # paso en agents y mux, coherencia y perfil
.\scripts\sidebar-annotations-check.ps1     # hallazgos en agents y mux, sin escribir
.\scripts\annotations-severity-check.ps1    # vista alta del mux, sin cambios en archivos
.\scripts\sidebar-trace-check.ps1           # traza de delegaciones en agents y mux
.\scripts\workflow-prompt-check.ps1         # prompt compuesto, sin rutas ni notas
.\scripts\instructions-check.ps1            # instrucciones por agente, de extremo a extremo
.\scripts\guard-check.ps1                   # guardarraíles, de extremo a extremo
.\scripts\guard-undo-check.ps1              # deshacer con backup preservado
.\scripts\skills-check.ps1                  # skills verificados, de extremo a extremo
.\scripts\profile-check.ps1                 # perfiles y derivación, de extremo a extremo
.\scripts\review-check.ps1                  # revisión por niveles, de extremo a extremo
.\scripts\review-annotate-check.ps1         # hallazgos a handoff acotado, sin escribir
.\scripts\review-sidebar-check.ps1          # revisión visible en agents, de extremo a extremo
.\scripts\delegate-check.ps1                # delegación con motivo, de extremo a extremo
.\scripts\delegated-panel-check.ps1         # panel delegado con token, de extremo a extremo
.\scripts\delegation-value-check.ps1        # veredicto y valor, de extremo a extremo
.\scripts\delegate-trace-check.ps1          # traza acotada del audit, sin escribir
.\scripts\delegation-soak.ps1               # soak corto del flujo de delegación
.\scripts\package.ps1                       # zip de Windows con checksum, sin publicar
.\scripts\stop.ps1                          # shutdown graceful
.\scripts\soak.ps1 -Minutes 60              # prueba de resistencia (pipe privado)
```

`delegation-soak.ps1` recorre apply, panel, retiro y veredicto durante 3 ciclos
(15–20 min) y deja sus artefactos en `target/delegation-soak-<sufijo>`; no corre
en CI. Ver `docs/decisions/0101`.

`package.ps1` arma `harpe-v<versión>-windows-x86_64.zip` con `harpe.exe`, el
README, el CHANGELOG, las licencias y la guía, más su `.sha256`; verifica los 6
archivos, `harpe --version` y el checksum. No compila ni publica: exige el
binario release y deja todo en `target/package`. Ver `docs/decisions/0119`.

`new.ps1` acepta `-Command` (por defecto `cmd.exe /c opencode`) como tokens
separados o como una sola cadena entre comillas; `attach.ps1` acepta `-Id`, y
todos aceptan `-Pipe` para usar un pipe propio. `mux.ps1` también acepta
`-Plain` para el modo tmux puro. Los archivos
temporales (`id`, `pid`, logs) van en `target/`, ignorado por git. `smoke.ps1` y
`soak.ps1` son no interactivos y usan pipes privados: no tocan el daemon del
pipe por defecto. Lo mismo hace `verify-mvp14.ps1`: crea dos sesiones OpenCode
en un pipe privado, abre el mux normal y luego con `-Plain`, y apaga sólo ese
daemon al terminar. `mux.ps1` acepta `-Ids`, `-Layout`, `-Prefix`, `-Fps` y un
array `-Tab` (separado por comas; PowerShell no permite repetir `-Tab`), por
ejemplo:

```powershell
.\scripts\mux.ps1 -Tab 'proyecto/repo:aaa,bbb','proyecto/tests:ccc'
```

Si se define `CARGO_TARGET_DIR`, los scripts toman los binarios de ahí (pero siguen
guardando el estado en `target/`). `mux.ps1` y `agents.ps1` comprueban que el
daemon esté vivo; si no, piden ejecutar `start.ps1` primero.

La CI ejecuta formato, clippy, tests y build de release en Windows, macOS y
Linux (`.github/workflows/ci.yml`).

El workflow `Release` (`.github/workflows/release.yml`) empaqueta en un tag
`v*` para Windows, macOS y Linux y deja un release en borrador; una corrida
manual sólo produce artifacts. El paquete de Windows se puede armar local con
`scripts/package.ps1`. Queda inerte hasta que haya remote y se publique. Ver
`docs/decisions/0120`.

Para ver el detalle de decisiones de arquitectura, ver `docs/decisions/`.

## Licencia

MIT OR Apache-2.0 — ver LICENSE-MIT y LICENSE-APACHE.
