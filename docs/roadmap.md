# Roadmap de Harpe

Fecha: 2026-12-04
Estado base: `0.6.0` **publicada** (release público); **155 targets**; 44 piezas
posteriores a `v0.1.0`; tags `v0.1.0` y `v0.6.0`. Las fases 0.3 a 0.6 están
completas; el plan de producto 0.3–1.0 vive en `docs/roadmap-1.0.md`.

Este documento ordena lo que falta. No es una promesa de fechas: es un mapa de
dependencias y de criterios para decidir qué sigue. Cada pieza mantiene las
reglas del proyecto: una idea por slice, tests antes, PTY real cuando aplica,
`fmt`/`clippy`/`build --release`/`verify-all` en verde, documentación en español
y commits del Orquestador.

## Identidad y eje

Harpe dejó de competir en paridad de mux. Su identidad es un **cockpit local y
determinista para flujos ODD/RDD** —Organic y Receipt-Driven Development, con
Gentle-AI como referencia de flujo—: agnóstico de agente y de modelo, con LLM
locales como caso de primera clase. Windows-first es una ventaja de calidad y
distribución, no la identidad. La paridad de teclas, vistas y detalles con otros
mux queda congelada; sólo se corrigen errores y se cuida la calidad.

El cockpit ya tiene las piezas del ciclo: `workflow`, `tasks`, `review`,
`receipts`, `delegate`, `memory` y `guard`. O2 sumó el proveedor local
declarado: `e` y `K` muestran qué motor y modelo se eligieron, sin llamarlos.
O3 sumó congelar y acusar: la CLI y `e` atan el recibo y el acuse al candidato
de cada panel, con los artefactos en el `.harpe` del proyecto. O4 sumó el routing
proporcional: `e` sugiere worker o reviewer según nivel y tamaño, sin ejecutar
nada. La fase ODD/RDD queda completa; el roadmap ordena publicar y la ventaja
Windows.

## Principios

- **Local primero y verificable.** Si no se puede probar en esta máquina, no se
  implementa a ciegas: se deja bloqueado y se dice por qué.
- **El motor decide, no el modelo.** Nada de inferir estado o calidad con un
  modelo; el producto no llama modelos para decidir.
- **El motor propone, la persona decide.** Un paso se muestra y se copia; nunca
  se ejecuta solo ni se acepta en nombre de alguien.
- **Archivos planos y reversibles.** Memoria, tareas, recibos, anotaciones y
  logs son legibles; lo que escribe Harpe tiene backup.
- **Sólo lectura por defecto.** Diff, comparación, filtro, búsqueda, capacidades,
  bandeja y flujo no escriben en el repo.
- **Agnóstico de agente y modelo.** Lo verificado se declara verificado; lo
  demás es `manual`/`sin verificar`, nunca una promesa.
- **Sin cuentas, telemetría ni nube.** Sin login obligatorio, sin IA propia, sin
  medición por créditos.
- **Una frontera clara con el agente.** Harpe ve PTY y teclas; no ve llamadas de
  herramienta ni conversaciones. Todo lo que dependa de eso exige hooks o una
  integración explícita y otra decisión.

## Hitos y criterios de salida

| Hito | Tema | Criterio para cerrarlo |
|------|------|------------------------|
| `0.6.0` | release actual | **Publicada** (44 piezas, 155 targets) en <https://github.com/Magamex/harpe/releases/tag/v0.6.0>, repo público; artefactos de Windows/macOS/Linux con checksums. El CI de master pendiente de verde por lint/tests multiplataforma. |
| `0.3.0` | ciclo ODD/RDD | O3 cerrado: el ciclo congelar → revisar → acusar se recorre desde el cockpit, con archivos locales y sin git. |
| `0.4.0` | routing y escala | O4 cerrado: `e` sugiere worker/reviewer de forma proporcional al tamaño y al nivel; la persona decide y nada se ejecuta. La paridad de agentes entra sólo si el flujo la necesita. |
| `1.0` | distribución | Windows como primera plataforma verificada, paquete e instalador, macOS/Linux a mano, soak, compatibilidad de protocolo y seguridad revisada. |

## Fase O — Cockpit ODD/RDD (0.2.x – 0.4.0)

Todo local, sin red ni segunda máquina. Es el eje del producto: cada pieza debe
fortalecer el ciclo de estado, tarea, recibo, revisión y acuse. La fase está
completa con O1–O4; no hay O5.

| ID | Pieza | Valor | Tamaño | Depende de | Verificación |
|----|-------|-------|--------|------------|--------------|
| O1 | **Hecho.** **Flujo en el cockpit** | `Prefijo+e` abre estado, siguiente paso, regla y evidencia de todo el tab; `y` copia el bloque y una sesión cerrada conserva su último paso. | S | `workflow next` | `flow` 4/4 + PTY a 80/62/120 |
| O2 | **Hecho.** **Proveedor local declarado** | `.harpe/providers.json` declara `kind`/`model`/`endpoint` por panel y `e`/`K` lo muestran con su clase local; no llama, no inyecta ni escribe. | M | O1 | `providers` 4/4 + PTY 62/80/120 sin red |
| O3 | **Hecho.** **RDD: congelar, revisar y acusar** | O3a: `review freeze --approve` + `review ack --approve` congela el candidato y exige acuse humano del mismo hash, con `.harpe` fuera del candidato y binding de recibo/acuse. O3b: `e` ata el candidato por panel, `y` copia freeze/acuse y `P` usa el worktree del panel. | M | O1, review y receipts | `rdd_view` 4/4 + `rdd` 6/6 + PTY 62/60/80/120 |
| O4 | **Hecho.** **Routing proporcional** | `providers.json` v2 aporta `roles.worker`/`roles.reviewer`; `e` sugiere rol y proveedor según nivel y tamaño, con el tamaño de la tarea del audit o de la única tarea abierta. Es una sugerencia: no ejecuta ni llama al modelo. | M | O2, O3 | `routing` 4/4 + PTY; nunca llama a un modelo ni ejecuta el paso |

**Cierre de la fase:** O1 en `120f9c6` + fixes `0db1735`/`7ab3a4e`
(`docs/decisions/0149`); O2 en `4905f30` + fixes `fb54c75`/`b4fbfdf`
(`docs/decisions/0150`); O3a en `d81f7c8` + fix `17eed10` (`docs/decisions/0151`);
O3b en `7a3da49` + `bb0a12a`/`4ca2114`/`80cf02c` (`docs/decisions/0152`); O4 en
`6e18a7e` + fix `bbcb0b3` (`docs/decisions/0153`). No hay O5: después siguen
publicar y Windows.

## Fase W — Ventaja Windows (transversal, candidata)

Windows-first no es la identidad, pero sí una ventaja si se verifica de punta a
punta. La fase O ya demostró valor; W1–W3 son candidatas después de publicar y D
sigue siendo la fase de distribución.

| ID | Pieza | Valor | Tamaño | Depende de | Verificación |
|----|-------|-------|--------|------------|--------------|
| W1 | **Hecho.** **ConPTY, pegado y atajos** | Verificado en Windows Terminal (default): arranque, foco, entrada, pegado, `Ctrl+Shift+Q` (tecla real: el mux sale y las sesiones siguen), resize y mouse por tests + pasada manual. ConHost queda como límite no probado (host legado). | M | máquina Windows | Checklist manual + PTY + teclado real |
| W2 | **Hecho.** **Rendimiento con agentes y modelo local** | Soak de 60 min con 6 agentes reales y `llama-server` (Gemma 4 E2B): daemon plano en 15,2 MB, contadores monótonos, 6/6 vivas y modelo sin crecimiento por encima del inicio. | M | build estable, O2 | 1 h de soak con métricas (CSV + fixture) |
| W3 | **Hecho.** **Instalador y actualización Windows** | Instalador Inno per-user sin admin (`%LOCALAPPDATA%\Programs\Harpe`), PATH de usuario y desinstalación; `harpe update --check` de sólo lectura. Release 0.7.0 con zip + setup y sus `.sha256`. Sin firma ni winget (1.0). | M | D2 | Instalación en limpio y desinstalación + `update --check` |

## Fase D — Distribución y calidad (transversal, 1.0)

| ID | Pieza | Valor | Tamaño | Depende de | Verificación |
|----|-------|-------|--------|------------|--------------|
| D1 | **Hecho.** **Publicar 0.6.0** | Repo público `Magamex/harpe`, remote, tag `v0.6.0`, workflow y release publicado con seis assets. | S | dueño | Tag + artefactos + `--version` |
| D2 | **Hecho.** **Paquete Windows 0.6.0** | Release con `harpe-v0.6.0-windows-x86_64.zip` de CI (4.072.269 B, SHA-256 `a7193928…`) y `.sha256`; también Linux/macOS. Sin MSI ni firma. | M | D1 | Zip descargado, hash comparado y `harpe --version` |
| D3 | **macOS/Linux a mano** | Lo que el CI no prueba: PTY, agente real, atajos, pegado. | M | máquinas | Checklist manual |
| D4 | **Soak y rendimiento** | 6+ agentes, memoria, buffers ocultos, git concurrente. | M | build estable | 1 h sin deriva |
| D5 | **Hecho.** **Seguridad** | Lista de denegación de rutas, filtro de secretos, revisión de permisos, dependencias. | M | D1 | Tests + revisión |
| D6 | **Hecho.** **Compatibilidad** | Protocolo versionado (`harpe-compat/v1`, `server.info`, `v`), `harpe compat`; sin migración de layout. | M | D1 | Tests de versiones |

## Fase A — Cerrada (histórico)

Se conserva como registro de lo que cerró el ciclo de review de la 0.2.0.

| ID | Pieza | Valor | Tamaño | Depende de | Verificación |
|----|-------|-------|--------|------------|--------------|
| A1 | **Hecho.** **Paquete de relevo** | Deja un Markdown con intención, revisión y estado (worktree, tarea, anotaciones y handoff) para que el humano lance al próximo agente; **no** mueve worktree, git ni conversación. | M | diff/anotaciones, delegate, tareas | Test de artefacto + PTY: paquete acotado, backup y `git status` intacto |
| A2 | **Hecho.** **Ir a la línea desde el diff/anotación** | Copiar `path:line` y saltar al panel o abrir la ruta; la línea real ya existe. | S | 0137 | Unitario de ruta + PTY de copia/salto |
| A3 | **Hecho.** **Buscar y filtrar anotaciones** | `A` con consulta y salto a la anotación; hoy sólo lista. | S | 0127, 0137 | Unitario del filtro + PTY |
| A4 | **Hecho.** **Buscar dentro de la salida filtrada** | `/` en el overlay de `O`, con resaltado y sin tocar el PTY. | S | 0135 | Unitario de matching + PTY |
| A5 | **Hecho.** **Paleta de acciones** | Una tecla abre un buscador de acciones del mux (`diff`, `cola`, `zoom`, `bandeja`, …) para descubrir sin memorizar el prefijo. | M | help/keys | Unitario de filtro + PTY |
| A6 | **Hecho.** **Editar un mensaje en cola** | Corregir un mensaje encolado sin borrarlo y volver a escribirlo. | S | 0131 | Unitario de edición + PTY |
| A7 | **Hecho.** **Bandeja con edad y última actividad** | Saber cuánto lleva esperando cada panel y qué dijo al final, sin abrir tres tabs. | M | 0132, snapshot | Unitario de cálculo + PTY |
| A8 | **Hecho.** **Redimensionar paneles con mouse** | Arrastrar el borde del layout para dar más espacio a un agente. | M | layout, mouse | Geometría pura + PTY |

## Fases B y C — Congeladas

Se conservan como referencia, no como trabajo activo. La paridad de mux dejó de
ser el eje y el producto es local: B y C se retoman sólo si una pieza O las
necesita y el dueño lo decide.

### Fase B — Paridad de agentes e integraciones

| ID | Pieza | Valor | Tamaño | Depende de | Verificación |
|----|-------|-------|--------|------------|--------------|
| B1 | **Verificar Claude Code** | Estado, instrucciones, skills, prompt y permisos reales; actualizar `K` y las convenciones. | M | máquina + agente | Prueba manual grabada + tests de lo puro |
| B2 | **Verificar Codex** | Lo mismo que B1. | M | máquina + agente | Ídem |
| B3 | **Hooks/estado oficial (opcional)** | Si el dueño lo aprueba: eventos del agente para estado exacto, en vez de sólo heurística. | L | decisión explícita | Prueba con cada agente; sin hooks, no se promete |
| B4 | **GitHub por worktree** | PR, checks y estado por worktree con `gh`; sólo lectura. | M | `gh auth` + red | Contratos con `gh` mock/real + PTY |
| B5 | **Cambio de cuentas y uso** | Ver límites/cuentas por agente; requiere credenciales y no debe filtrar secretos. | L | decisión + credenciales | Tests de no-fuga + prueba manual |
| B6 | **Bloques/turnos con costo** | Turnos con estado, salida y costo, estilo Warp; depende de integración, no de parsear la TUI. | XL | B3/B5 | Exploratoria; no entra sin diseño aparte |

### Fase C — Remoto y colaboración

| ID | Pieza | Valor | Tamaño | Depende de | Verificación |
|----|-------|-------|--------|------------|--------------|
| C1 | **Transporte remoto** | Cliente local contra servidor por SSH o TLS; autenticación y tokens por alcance. | XL | segunda máquina | Prueba real entre dos máquinas; sin eso, no se implementa |
| C2 | **Cliente remoto** | Adjuntar/desadjuntar por red, reconexión y pegado de imágenes. | L | C1 | PTY remoto + caída de red |
| C3 | **Permisos y auditoría** | Scopes por cliente, acciones destructivas con confirmación, registro local. | L | C1 | Tests de permisos + no-fuga |
| C4 | **Web/móvil** | Un cliente sobre el mismo servidor. | XL | C1/C2 | Prototipo, no compromiso de 1.0 |
| C5 | **Multiusuario** | Varias personas sobre el mismo servidor. | XL | C1/C3 | Exploratoria |

**Puerta:** C1 sigue siendo la decisión de producto más grande y contradice el
eje local si se adelanta. No se planifica hasta que O1–O4 estén cerrados y el
dueño elija transporte, auth y una segunda máquina.

## Lo que no está planificado (y por qué)

- **Paridad de mux.** Se congela: teclas o vistas que sólo igualan a otro mux no
  entran si no fortalecen el ciclo ODD/RDD.
- **Ejecutar el paso automáticamente.** El motor propone y la persona decide; un
  `y` copia, no dispara.
- **Llamar al endpoint declarado o inyectar su configuración.** O2 sólo declara y
  muestra; ejecutar, medir o cambiar el modelo exige otra decisión.
- **Modelo propio, login obligatorio, telemetría o nube.** Fuera del producto.
- **Filtrar el flujo del PTY en vivo.** Rompería fidelidad y pantalla alterna;
  el filtro es bajo demanda (0135).
- **Merge, side-by-side o edición desde el diff.** El review es de lectura; el
  merge lo decide una persona en git.
- **Persistencia de la cola o de anotaciones entre sesiones.** Son memoria de
  conversación; se exportan si hacen falta.
- **Broadcast fuera del fan.** Multiplica el riesgo sin un caso de uso claro.
- **Permisos internos del agente sin hooks.** Harpe no los ve; la confianza es
  de entrada (0134).
- **Móvil/web o remoto antes que el ciclo local.** Sería construir dos veces y
  diluye la identidad.

## Decisiones que dependen del dueño

1. **Publicar 0.6.0**: agregar remote, `gh auth` y crear el tag; el workflow ya
   deja el release en borrador.
2. **Windows**: decidir si W1–W3 se adelantan a D2 o van después del release.
3. **B/C**: hooks, GitHub, remoto y multiusuario siguen congelados hasta que una
   pieza O los pida.

## Próximos pasos

La 0.7.0 quedó **publicada** con el instalador per-user (W3a) y
`harpe update --check` (W3b), sobre las 44 piezas y 155 targets de la 0.6.0
(156 con el test de `update`). Lo que sigue, en orden de dependencia:

1. **W1 — ConPTY, pegado y atajos.** Verificación real en Windows y los fixes
   que salgan.
2. **W2 — Soak con agentes y modelo local.** 1 h con 6+ agentes y métricas.
3. **D3/D4 — macOS/Linux a mano y soak.** Lo que CI no prueba.

Firma de código, winget y auto-update quedan para 1.0 (decisión 0166).

O1 quedó documentado en `docs/decisions/0149`, O2 en `docs/decisions/0150`, O3
en `docs/decisions/0151` y `docs/decisions/0152`, O4 en
`docs/decisions/0153`, D2 en `docs/decisions/0154`, la shell web en
`docs/decisions/0155`, su diff/bandeja/routing en `docs/decisions/0156`, la
terminal web en `docs/decisions/0157`, los comandos guardados en
`docs/decisions/0158`, las capas flotantes en `docs/decisions/0159`, la
configuración web en `docs/decisions/0160`, el workflow configurable en
`docs/decisions/0161`, los bots en `docs/decisions/0162`, el motor de
verificación web en `docs/decisions/0163`, la evidencia en el cockpit en
`docs/decisions/0164` y la release 0.6.0 en `docs/decisions/0165`; la paridad de
mux ya no es una decisión pendiente. El plan 0.3–1.0 (FODA, pilares, fases y
aportes de Rex) está en `docs/roadmap-1.0.md`.
