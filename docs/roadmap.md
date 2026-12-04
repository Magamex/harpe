# Roadmap de Harpe

Fecha: 2026-12-04
Estado base: `0.2.0` **cerrada en lo funcional**, sin publicar; **143 targets**;
31 piezas posteriores a `v0.1.0`; tag público `v0.1.0` en `126fa8c`; HEAD
`17eed10`.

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
O3a sumó congelar y acusar en la CLI, con el recibo y el acuse atados al
candidato actual; el cockpit lo espera en O3b. El roadmap ordena lo que falta
para que ese ciclo se pueda recorrer sin salir del mux: ver el paso, declarar y
ver el proveedor local, congelar y acusar un recibo, y rutear el trabajo de forma
proporcional.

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
| `0.2.0` | base actual | **Cerrada en lo funcional** (31 piezas, 143 targets); falta publicar con remote/`gh auth`, binarios/checksums y verificación manual en Windows. |
| `0.3.0` | ciclo ODD/RDD | O3 completo: O3a ya hecho y O3b pendiente; el ciclo congelar → revisar → acusar se recorre desde el cockpit, con archivos locales y sin git. |
| `0.4.0` | routing y escala | O4: el paso sugiere proveedor/modelo de forma proporcional al tamaño y al riesgo; la persona decide. La paridad de agentes entra sólo si el flujo la necesita. |
| `1.0` | distribución | Windows como primera plataforma verificada, paquete e instalador, macOS/Linux a mano, soak, compatibilidad de protocolo y seguridad revisada. |

## Fase O — Cockpit ODD/RDD (0.2.x / 0.3.0)

Todo local, sin red ni segunda máquina. Es el eje del producto: cada pieza debe
fortalecer el ciclo de estado, tarea, recibo, revisión y acuse.

| ID | Pieza | Valor | Tamaño | Depende de | Verificación |
|----|-------|-------|--------|------------|--------------|
| O1 | **Hecho.** **Flujo en el cockpit** | `Prefijo+e` abre estado, siguiente paso, regla y evidencia de todo el tab; `y` copia el bloque y una sesión cerrada conserva su último paso. | S | `workflow next` | `flow` 4/4 + PTY a 80/62/120 |
| O2 | **Hecho.** **Proveedor local declarado** | `.harpe/providers.json` declara `kind`/`model`/`endpoint` por panel y `e`/`K` lo muestran con su clase local; no llama, no inyecta ni escribe. | M | O1 | `providers` 4/4 + PTY 62/80/120 sin red |
| O3 | **En curso (O3a hecho; O3b pendiente).** **RDD: congelar, revisar y acusar** | O3a: `review freeze --approve` + `review ack --approve` congela el candidato y exige acuse humano del mismo hash, con `.harpe` fuera del candidato y binding de recibo/acuse. O3b: llevar el candidato por panel/worktree a `e`. | M | O1, review y receipts | `rdd` 6/6 + PTY; backup y `git status` intactos |
| O4 | **Routing proporcional** | El paso propone proveedor/modelo según tamaño y nivel de revisión; es una sugerencia, no una ejecución. | M | O2, O3 | Tabla pura + PTY; nunca llama a un modelo ni ejecuta el paso |

**Orden sugerido:** O3b → O4. O1 quedó en `120f9c6` + fixes
`0db1735`/`7ab3a4e` (`docs/decisions/0149`); O2 en `4905f30` + fixes
`fb54c75`/`b4fbfdf` (`docs/decisions/0150`); O3a en `d81f7c8` + fix `17eed10`
(`docs/decisions/0151`). O3b no inventa un formato de recibo nuevo si `receipts`
ya alcanza; O4 espera a que O3 cierre.

## Fase W — Ventaja Windows (transversal, candidata)

Windows-first no es la identidad, pero sí una ventaja si se verifica de punta a
punta. Estas piezas no se prometen hasta que O1–O3 demuestren valor; D sigue
siendo la fase de distribución.

| ID | Pieza | Valor | Tamaño | Depende de | Verificación |
|----|-------|-------|--------|------------|--------------|
| W1 | **ConPTY, pegado y atajos** | Matriz de terminales Windows: resize, pegado, foco, `Ctrl+Shift+Q` y arrastre, con lo que realmente funciona. | M | máquina Windows | Checklist manual grabado + PTY |
| W2 | **Rendimiento con agentes y modelo local** | 6+ agentes y un proceso de modelo local sin deriva de memoria ni buffers. | M | build estable, O2 | 1 h de soak con métricas |
| W3 | **Paquete e instalación Windows** | Zip, checksums, guía y actualización; la primera plataforma del release. | S | D1 | Paquete extraído y ejecutado en limpio |

## Fase D — Distribución y calidad (transversal, 1.0)

| ID | Pieza | Valor | Tamaño | Depende de | Verificación |
|----|-------|-------|--------|------------|--------------|
| D1 | **Publicar 0.2.0** | Remote + `gh auth`, tag `v0.2.0`, workflow, borrador de release. | S | dueño | Tag + artefactos + `--version` |
| D2 | **Binarios e instalador** | Windows zip primero; macOS/Linux tar.gz, checksums y guía de instalación. | M | D1 | Paquete extraído y ejecutado |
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

1. **Publicar 0.2.0**: agregar remote, `gh auth` y crear el tag; el workflow ya
   deja el release en borrador.
2. **O3b**: confirmar el candidato por panel/worktree y cómo se pide el acuse en
   `e`; el alcance CLI de O3a ya quedó fijado en `docs/decisions/0151`.
3. **O4**: aceptar que el routing sea una sugerencia proporcional y no una
   ejecución automática; definir el insumo (tamaño, revisión o ambos).
4. **Windows**: decidir si W1–W3 se adelantan a D2 o van después del release.
5. **B/C**: hooks, GitHub, remoto y multiusuario siguen congelados hasta que una
   pieza O los pida.

## Próximos pasos

La 0.2.0 quedó **cerrada en lo funcional** con A1–A8, D5, D6, O1, O2 y O3a
hechos, **31 piezas** y **143 targets**. Lo que sigue, en orden de dependencia:

1. **O3b — Candidato por panel en el cockpit.** Llevar el candidato
   por panel/worktree a `e`, exigir el acuse donde se ve el paso y corregir
   `compose_prompt` para delegados.
2. **O4 — Routing proporcional.** Sugerir proveedor/modelo por tamaño y revisión;
   nunca ejecutar el paso.
3. **D1 — Publicar 0.2.0.** En paralelo si aparecen remote y `gh auth`: tag,
   workflow, borrador, binarios/checksums y verificación manual Windows.
4. **W1–W3 y B/C** sólo después de O3–O4 y de una decisión explícita del dueño.

O1 quedó documentado en `docs/decisions/0149`, O2 en `docs/decisions/0150` y O3a
en `docs/decisions/0151`; la paridad de mux ya no es una decisión pendiente y
O3b es la pieza abierta de O3.
