# Guía de inicio

Recorrido corto para pasar de un repo recién clonado a delegar un trabajo real
desde el mux. Son ocho pasos; los cinco primeros son el camino mínimo.

Harpe está en MVP fase 1 y **no es apto para producción**. La versión `0.15.0`
incorpora un instalador per-user para Windows y mantiene el zip portable; los
artefactos y su `.sha256` están en el
[release](https://github.com/Magamex/harpe/releases/tag/v0.15.0); verificalos con
`Get-FileHash`. Compilar desde el código sigue siendo el camino verificado.

### Instalador per-user (recomendado)

`harpe-v0.15.0-windows-x86_64-setup.exe` no pide administrador: instala en
`%LOCALAPPDATA%\Programs\Harpe`, agrega esa carpeta al PATH del usuario y deja
una entrada para desinstalar desde "Aplicaciones instaladas". No toca los
`.harpe/` de tus proyectos. Windows puede mostrar SmartScreen porque no está
firmado; el checksum protege la integridad, no la autenticidad.

El zip `harpe-v0.15.0-windows-x86_64.zip` sigue siendo la vía portable: descomprimí
y ejecutá `harpe.exe`; para el PATH manual, agregá la carpeta al PATH del usuario.

## 1. Antes de empezar

Necesitás:

- Windows 10 u 11, con Windows Terminal o PowerShell 7.
- Rust y Git si vas a compilar (esta guía asume que sí).
- Un repo git de prueba, no el repo real, para las primeras delegaciones.
- OpenCode instalado y verificado; Claude y Codex están documentados, pero
  OpenCode es el camino probado de extremo a extremo.

Comprobá las herramientas:

```powershell
git --version
cargo --version
rustc --version
```

Si `cargo` o `rustc` fallan, instalá Rust con `rustup` y volvé a abrir la
terminal.

## 2. Compilar y arrancar el daemon

La primera compilación usa el binario release:

```powershell
cargo build --release
.\target\release\harpe.exe server serve
```

En el resto de la guía, `harpe` es `.\target\release\harpe.exe` o el binario del
PATH. El comando del daemon es `harpe server serve`; sólo la primera vez hace
falta la ruta completa. El daemon es dueño de los PTY: crear sesiones, adjuntar y
cerrar el cliente no lo mata, y las sesiones siguen vivas. Escucha en el pipe
local por defecto (`\\.\pipe\harpe`); `Ctrl+C` en esa terminal lo detiene.

Dejá esa terminal abierta y usá otra para los pasos siguientes. `harpe compat`
informa binario, protocolo, daemon y schemas; no escribe.

## 3. Primera sesión y `harpe agents`

Creá una sesión que arranque OpenCode, listala y adjuntate:

```powershell
harpe server new -- cmd.exe /c opencode
harpe agents
harpe server attach <id>
```

`harpe agents` muestra una fila por sesión con estado, decisión pendiente,
scrollback y recursos del árbol de procesos. Usá el id que imprime
`server new` o el de la fila de `agents` en lugar de `<id>`. Movete con `j`/`k`
o las flechas, `Enter` adjunta a la sesión enfocada y `q` sale. Dentro de una
sesión adjunta, `Ctrl+Shift+Q` desadjunta y la deja viva en el daemon.

Si `harpe agents` no muestra nada, revisá que el daemon siga en la otra terminal
y que ambos usen el mismo pipe.

## 4. El mux

El mux abre un panel por sesión viva:

```powershell
harpe mux
```

Para una terminal sin estados de agente:

```powershell
harpe mux --plain
```

Si querés avisos del sistema cuando un panel necesita decisión y la ventana no
tiene foco, `harpe mux --notify` (o automático en terminales compatibles);
`--no-notify` lo apaga y `--plain` gana.

Para repartir sesiones en pestañas y workspaces desde el arranque:

```powershell
harpe mux --tab 'proyecto/repo:aaa,bbb' --tab 'proyecto/tests:ccc'
```

Cada `--tab` es `[workspace/][nombre:]id1,id2,...` y se puede repetir. Para
recuperar la disposición guardada:

```powershell
harpe mux --restore-layout
```

Y para ver la tabla de teclas sin abrir nada:

```powershell
harpe keys --view mux
```

`Ctrl+B` arma el prefijo. Después:

- `?` abre la ayuda; `s` guarda el layout con confirmación `y/N`.
- `n`/`p` o `↑`/`↓` mueven el foco; `0..9` enfoca por índice; `Espacio` cambia
  de layout.
- Arrastrá un borde interno para redimensionar el par; `s` guarda layout y
  ratios.
- `t`/`T` cambia de tab; `w`/`W` de workspace.
- `c` crea un tab, `a` agrega sesiones y `x` cierra.
- `d` desadjunta del mux y `q` sale.
- `m`/`M` mueve el panel enfocado al tab siguiente o anterior; `<`/`>` al
  workspace siguiente o anterior.
- `,`/`.` reordena el tab activo; `r`/`R` renombra tab o workspace; `N` crea un
  workspace nuevo con el panel enfocado.
- `i` encola un mensaje para el panel enfocado; sale al quedar idle, o `Enter`
  en la lista para enviarlo ya con `y/N`. En la lista, `e` corrige un mensaje sin
  borrarlo.
- `I` abre la bandeja de lo que espera (permiso, error, cola o cerrado);
  `Enter` salta al panel. Muestra cuánto lleva esperando y la última línea del
  tab activo.
- `e` abre el flujo ODD/RDD del tab: estado, siguiente paso, regla y evidencia
  por panel. `y` copia el bloque del paso, `r` refresca y `Esc` cierra; es de
  sólo lectura.
- `.harpe/providers.json` declara proveedor/modelo/endpoint por panel; `e` y `K`
  lo muestran como `declarado` y no se llama al endpoint.
- `harpe serve --project <ruta>` (repetible) y `/projects`: árbol de cada
  proyecto y visor de archivos read-only con números de línea; `.git` y sus
  alias no se exponen, symlinks/`..` se rechazan, 500 entradas y 256 KiB por
  archivo. No escribe.
- `harpe providers detect` (CLI, sin daemon) lista Ollama/LM Studio/llama.cpp en
  loopback y sus modelos; sólo lectura, sin ejecutar prompts. `--json` emite
  `harpe-providers-detect/v1`. En `K`, una línea `local: …` muestra los
  detectados (o `sin runtimes`); `r` refresca. En `/config` el panel de modelos
  locales ayuda a declararlos en `providers.json` con botones que editan el
  JSON; guardá con el botón existente (`--allow-write`).
- `K` muestra qué soporta el panel (pegado, mouse, foco, convenciones
  verificadas); `r` refresca.
- `Y` sube un pase de 15 min o baja a manual; en manual `Ctrl+C` pide siempre.
- `O` abre la salida reciente filtrada; `t` alterna cruda y `w` guarda el log
  crudo. Dentro, `/` busca y `Enter` salta al panel en esa línea.
- `X` busca en todos los paneles del tab; `Enter` salta al panel/línea.
- `Z` amplía el panel enfocado; `Esc` vuelve al layout.
- `H` en un panel delegado deja un relevo en `.harpe/handoffs/<id8>.md` para el
  próximo agente.
- `:` abre la paleta; escribí el nombre (incluye `j`/`k`) y `Enter` ejecuta.
- `h` abre el historial de avisos del mux.

En RDD, `e` muestra candidato/nivel/lentes/acuse y `y` copia el freeze o el
acuse; los artefactos del delegado se crean desde la raíz del proyecto con
`--repo <worktree>`.

En `providers.json` v2, `roles.worker`/`roles.reviewer` declaran el modelo de
cada rol; `e` agrega `routing:` como sugerencia, no lo ejecuta.

El prefijo se repite para enviarlo al PTY del panel enfocado.

## 5. Delegar en cinco minutos

Esta es la pieza central: un agente trabaja en un worktree aislado, con un
candidato congelado y un handoff acotado.

Dentro del mux, sobre una fila:

1. `D` abre el formulario de delegación.
2. `Tab` recorre comando, motivo, tarea y rutas.
3. El motivo es uno de `explorar`, `paralelo` o `verificar`.
4. En `rutas`, `Espacio` marca o desmarca y `a` alterna todas; por defecto van
   todas.
5. `Enter` muestra el plan: archivos, bytes y hash del candidato.
6. `v` abre el handoff completo dentro de la confirmación; `j`/`k` lo desplazan.
7. `y` crea el worktree, lanza el panel delegado y audita la delegación.

Nada se ejecuta solo: el plan no escribe, y en el mux el `apply` necesita la
confirmación `y`. Un panel delegado sólo se adjunta al mux si le pasás su token
una vez con `--token ID=TOKEN` (repetible); el token queda en memoria y no
aparece en `session.list`.

Si lanzaste un fan (varios comandos en `D`), `Prefijo+C` compara los worktrees:
`fanN`, archivos y `difiere`/`solo en`, con `Enter` para el diff. `Prefijo+B`
difunde el mismo mensaje a sus paneles: `y/N` confirma y cada cola lo envía al
quedar idle.

En la cola o en la difusión, `Enter` agrega una línea y `F2` envía; un prompt
multilínea sólo va a paneles que aceptan pegado.

Después del trabajo:

- `G` abre el diff del panel (su worktree si es delegado; el cwd del mux si es
  humano); `n`/`p` cambia de archivo, `y` copia la ruta y `Esc` cierra. Ahí `a`
  anota la línea, `A` lista las notas y `w` deja el handoff en
  `.harpe/annotations/`; el gutter muestra la línea real y `w` la exporta. `L`
  copia `archivo:línea` para pegarlo en el agente o editor. En `A`, `/` filtra y
  `Esc` limpia antes de cerrar.
- `b` sobre la fila delegada (lista de sesiones o inventario) retira el
  worktree; si el panel está vivo y el mux conserva su token, lo cierra y
  después borra.
- `V` registra el veredicto humano: `1` valió, `2` no valió, `3` incierto, más
  una nota obligatoria de hasta 200 caracteres.
- `L` abre el inventario de delegaciones; `/` filtra, `i` abre el detalle de un
  aviso, `y` copia la ruta completa y `b` retira una fila sin panel (o una viva
  si el mux conserva su token).

Los mismos pasos desde la CLI:

```powershell
harpe delegate plan --task <id>
harpe delegate apply --task <id> --approve
harpe delegate list
harpe delegate outcome --worktree <ruta> --verdict valio --note 'encontró la causa'
harpe delegate value
harpe delegate remove --worktree <ruta> --approve
harpe delegate prune
harpe server retire <id> --token <token> --approve
```

`plan`, `list`, `value`, `trace` y `prune` sin `--approve` son de sólo lectura;
`prune` sólo lista hasta que se aprueba. `apply` y `remove` no sobrescriben
destinos y dejan una línea en `.harpe/delegations.jsonl`. Si un worktree tiene un
panel vivo, el camino seguro para borrarlo es `server retire` con su token, no
`delegate remove` a ciegas.

## 6. Opcional: memoria, tareas, instrucciones, skills y workflow

Memoria de proyecto en Markdown:

```powershell
harpe memory init
harpe memory add --title 'Usar sysinfo' --kind decision --why 'medir el proceso' --body 'El daemon muestrea cada segundo.'
harpe memory search sysinfo
harpe memory context --limit 10
```

Tareas proporcionales: las chicas corren directo y no crean archivo; las grandes
generan un documento con especificación, avance y pendiente:

```powershell
harpe tasks init
harpe tasks plan --title 'Corregir un typo' --spec 'Cambiar Colour por Color.'
harpe tasks list
harpe tasks show <id>
harpe tasks update <id> --advance 'probé el cambio' --pending 'falta el rollback'
harpe tasks prompt <id>
```

El guard rechaza rutas fuera del repo, junctions y `.env `; `tasks update` no
guarda secretos.

Instrucciones y skills por contexto:

```powershell
harpe instructions init
harpe skills init
```

Si trabajás con un agente dentro de Harpe, `harpe skills builtin --apply` y
`harpe skills install --apply` le dejan la skill de Harpe.

Workflow derivado de archivos, de sólo lectura:

```powershell
harpe workflow state
harpe workflow next
harpe workflow handoff --text
harpe workflow prompt --text
```

El detalle de cada pieza está en el [README](../README.md); acá sólo van los
comandos de arranque.

## 7. Guardar la disposición

Con el prefijo armado, `s` abre un modal `y/N`: `y` escribe
`.harpe/mux-layout.json` con backup y reemplazo atómico; `n` no toca archivos.
Al volver a arrancar con `--restore-layout`, Harpe restaura workspace, tab, foco
y layout; las sesiones que ya no estén vivas se omiten con un aviso y no se
reviven.

Los nombres de tabs y workspaces (`r`/`R`) y el orden (`m/M`, `<`/`>`, `,`/`.`)
se guardan en ese mismo archivo. El layout sólo se escribe con `s`: los
movimientos no lo guardan solos.

## 8. Límites y problemas

- MVP fase 1, no producción. Windows es la plataforma verificada a mano; macOS y
  Linux pasan formato, clippy, tests y build en CI, pero la verificación manual
  queda pendiente.
- Los binarios publicados están en las
  [releases](https://github.com/Magamex/harpe/releases); si el ejecutable no
  arranca, compilá desde el código con `cargo build --release`.
- «No hay sesiones»: el daemon no está corriendo, está en otra terminal o ambos
  clientes usan pipes distintos.
- Un panel delegado no aparece: al mux le falta `--token ID=TOKEN`. Sin token, el
  cierre o el retiro siguen pidiendo `--token`.
- El prefijo no responde: hay que armar `Ctrl+B` y después la tecla; en el
  picker, además, el campo de filtro captura las letras.
- Los títulos se ven sin estado: puede ser `--plain`, que oculta el icono del
  detector y la evidencia de las filas.
- Un worktree ausente que sigue en `git worktree list` se poda con
  `harpe delegate prune`; revisá el dry-run antes de aprobar.
- `harpe update --check` sólo comprueba: no descarga ni reemplaza el binario. Si
  dice `actualización disponible`, bajá el instalador o el zip del release.

Más detalle:

- [README](../README.md)
- [Decisiones de diseño](decisions/)
- `harpe keys --view mux` para la tabla de teclas del mux.
