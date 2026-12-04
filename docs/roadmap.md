# Roadmap de Harpe

Fecha: 2026-12-04
Estado base: `0.2.0` **cerrada en lo funcional**, sin publicar; **135 targets**;
24 piezas posteriores a `v0.1.0`; tag público `v0.1.0` en `126fa8c`; HEAD
`ec3aec8`.

Este documento ordena lo que falta. No es una promesa de fechas: es un mapa de
dependencias y de criterios para decidir qué sigue. Cada pieza mantiene las
reglas del proyecto: una idea por slice, tests antes, PTY real cuando aplica,
`fmt`/`clippy`/`build --release`/`verify-all` en verde, documentación en español
y commits del Orquestador.

## Principios

- **Local primero y verificable.** Si no se puede probar en esta máquina, no se
  implementa a ciegas: se deja bloqueado y se dice por qué.
- **El motor decide, no el modelo.** Nada de inferir estado o calidad con un
  modelo; el producto no llama modelos.
- **Archivos planos y reversibles.** Memoria, tareas, recibos, anotaciones y
  logs son legibles; lo que escribe Harpe tiene backup.
- **Sólo lectura por defecto.** Diff, comparación, filtro, búsqueda, capacidades
  y bandeja no escriben en el repo.
- **Agnóstico de agente.** Lo verificado se declara verificado; lo demás es
  `manual`/`sin verificar`, nunca una promesa.
- **Sin cuentas, telemetría ni nube.** Sin login obligatorio, sin IA propia, sin
  medición por créditos.
- **Una frontera clara con el agente.** Harpe ve PTY y teclas; no ve llamadas de
  herramienta ni conversaciones. Todo lo que dependa de eso exige hooks o una
  integración explícita y otra decisión.

## Hitos y criterios de salida

| Hito | Tema | Criterio para cerrarlo |
|------|------|------------------------|
| `0.2.0` | base actual | **Cerrada en lo funcional** (24 piezas, 135 targets); falta publicar con remote/`gh auth`, binarios/checksums y verificación manual en Windows. |
| `0.3.0` | review y contexto | El ciclo “delegar → revisar → anotar → devolver al agente” se hace sin salir del mux, con línea real y handoff. |
| `0.4.0` | paridad de agentes | Claude Code y Codex tienen estado/convenciones verificadas y capacidades honestas; GitHub entra si hay `gh auth`. |
| `0.5.0` | remoto | Cliente local contra servidor remoto por SSH/TLS con auth, probado en una segunda máquina. |
| `1.0` | distribución | Binarios/instalador, macOS y Linux verificados a mano, soak, compatibilidad de protocolo y seguridad revisada. |

## Fase A — Cerrar el ciclo de review (0.2.x / 0.3.0)

Todo local, sin red ni segunda máquina.

| ID | Pieza | Valor | Tamaño | Depende de | Verificación |
|----|-------|-------|--------|------------|--------------|
| A1 | **Hecho.** **Paquete de relevo** | Deja un Markdown con intención, revisión y estado (worktree, tarea, anotaciones y handoff) para que el humano lance al próximo agente; **no** mueve worktree, git ni conversación. | M | diff/anotaciones, delegate, tareas | Test de artefacto + PTY: paquete acotado, backup y `git status` intacto |
| A2 | **Hecho.** **Ir a la línea desde el diff/anotación** | Copiar `path:line` y saltar al panel o abrir la ruta; la línea real ya existe. | S | 0137 | Unitario de ruta + PTY de copia/salto |
| A3 | **Hecho.** **Buscar y filtrar anotaciones** | `A` con consulta y salto a la anotación; hoy sólo lista. | S | 0127, 0137 | Unitario del filtro + PTY |
| A4 | **Hecho.** **Buscar dentro de la salida filtrada** | `/` en el overlay de `O`, con resaltado y sin tocar el PTY. | S | 0135 | Unitario de matching + PTY |
| A5 | **Hecho.** **Paleta de acciones** | Una tecla abre un buscador de acciones del mux (`diff`, `cola`, `zoom`, `bandeja`, …) para descubrir sin memorizar el prefijo. | M | help/keys | Unitario de filtro + PTY |
| A6 | **Hecho.** **Editar un mensaje en cola** | Corregir un mensaje encolado sin borrarlo y volver a escribirlo. | S | 0131 | Unitario de edición + PTY |
| A7 | **Hecho.** **Bandeja con edad y última actividad** | Saber cuánto lleva esperando cada panel y qué dijo al final, sin abrir tres tabs. | M | 0132, snapshot | Unitario de cálculo + PTY |
| A8 | **Pendiente.** **Redimensionar paneles con mouse** | Arrastrar el borde del layout para dar más espacio a un agente. | M | layout, mouse | Geometría pura + PTY |

**Orden sugerido:** A2 → A3 → A6 → A1 → A5 → A4 → A7 → A8. A1 es la más valiosa
pero conviene después de A2/A3 porque se apoya en anotaciones y línea real.
Mover el trabajo real —commits, worktree o conversación— queda como pieza aparte
y exige un commit explícito.

## Fase B — Paridad de agentes e integraciones (0.4.0)

Requiere trabajo de campo con cada agente y, para GitHub, credenciales.

| ID | Pieza | Valor | Tamaño | Depende de | Verificación |
|----|-------|-------|--------|------------|--------------|
| B1 | **Verificar Claude Code** | Estado, instrucciones, skills, prompt y permisos reales; actualizar `K` y las convenciones. | M | máquina + agente | Prueba manual grabada + tests de lo puro |
| B2 | **Verificar Codex** | Lo mismo que B1. | M | máquina + agente | Ídem |
| B3 | **Hooks/estado oficial (opcional)** | Si el dueño lo aprueba: eventos del agente para estado exacto, en vez de sólo heurística. | L | decisión explícita | Prueba con cada agente; sin hooks, no se promete |
| B4 | **GitHub por worktree** | PR, checks y estado por worktree con `gh`; sólo lectura. | M | `gh auth` + red | Contratos con `gh` mock/real + PTY |
| B5 | **Cambio de cuentas y uso** | Ver límites/cuentas por agente; requiere credenciales y no debe filtrar secretos. | L | decisión + credenciales | Tests de no-fuga + prueba manual |
| B6 | **Bloques/turnos con costo** | Turnos con estado, salida y costo, estilo Warp; depende de integración, no de parsear la TUI. | XL | B3/B5 | Exploratoria; no entra sin diseño aparte |

**Puerta:** B1/B2 no empiezan sin una sesión real de cada agente y una decision
escrita. B3/B5/B6 no se prometen hasta que el dueño acepte el costo y el riesgo.

## Fase C — Remoto y colaboración (0.5.0)

| ID | Pieza | Valor | Tamaño | Depende de | Verificación |
|----|-------|-------|--------|------------|--------------|
| C1 | **Transporte remoto** | Cliente local contra servidor por SSH o TLS; autenticación y tokens por alcance. | XL | segunda máquina | Prueba real entre dos máquinas; sin eso, no se implementa |
| C2 | **Cliente remoto** | Adjuntar/desadjuntar por red, reconexión y pegado de imágenes. | L | C1 | PTY remoto + caída de red |
| C3 | **Permisos y auditoría** | Scopes por cliente, acciones destructivas con confirmación, registro local. | L | C1 | Tests de permisos + no-fuga |
| C4 | **Web/móvil** | Un cliente sobre el mismo servidor. | XL | C1/C2 | Prototipo, no compromiso de 1.0 |
| C5 | **Multiusuario** | Varias personas sobre el mismo servidor. | XL | C1/C3 | Exploratoria |

**Puerta:** C1 es la decisión de producto más grande. Necesita una segunda
máquina, un transporte elegido y una política de auth antes de escribir código.
C4/C5 no se planifican hasta que C1 esté verificado.

## Fase D — Distribución y calidad (transversal, 1.0)

| ID | Pieza | Valor | Tamaño | Depende de | Verificación |
|----|-------|-------|--------|------------|--------------|
| D1 | **Publicar 0.2.0** | Remote + `gh auth`, tag `v0.2.0`, workflow, borrador de release. | S | dueño | Tag + artefactos + `--version` |
| D2 | **Binarios e instalador** | Windows zip, macOS/Linux tar.gz, checksums, guía de instalación. | M | D1 | Paquete extraído y ejecutado |
| D3 | **macOS/Linux a mano** | Lo que el CI no prueba: PTY, agente real, atajos, pegado. | M | máquinas | Checklist manual |
| D4 | **Soak y rendimiento** | 6+ agentes, memoria, buffers ocultos, git concurrente. | M | build estable | 1 h sin deriva |
| D5 | **Seguridad** | Lista de denegación de rutas, filtro de secretos, revisión de permisos, dependencias. | M | D1 | Tests + revisión |
| D6 | **Compatibilidad** | Protocolo versionado, migración de layout, deprecaciones. | M | D1 | Tests de versiones |

## Lo que no está planificado (y por qué)

- **Filtrar el flujo del PTY en vivo.** Rompería fidelidad y pantalla alterna;
  el filtro es bajo demanda (0135).
- **Merge, side-by-side o edición desde el diff.** El review es de lectura; el
  merge lo decide una persona en git.
- **Modelo propio, login obligatorio, telemetría o nube.** Fuera del producto.
- **Persistencia de la cola o de anotaciones entre sesiones.** Son memoria de
  conversación; se exportan si hacen falta.
- **Broadcast fuera del fan.** Multiplica el riesgo sin un caso de uso claro.
- **Permisos internos del agente sin hooks.** Harpe no los ve; la confianza es
  de entrada (0134).
- **Móvil/web antes que remoto.** Sería construir dos veces.

## Decisiones que dependen del dueño

1. **Publicar 0.2.0**: agregar remote, `gh auth` y crear el tag; el workflow ya
   deja el release en borrador.
2. **Remoto**: elegir SSH frente a TLS, política de auth y conseguir una segunda
   máquina para verificar.
3. **GitHub**: confirmar cuenta/scopes y si el valor justifica la dependencia.
4. **Hooks**: aceptar o rechazar la integración con agentes; sin eso, B3/B5/B6
   quedan fuera.
5. **A8**: hacerlo antes o después de publicar; no bloquea el release.
6. **Multiusuario/web/móvil**: decidir si son parte de la visión o quedan fuera
   de 1.0.

## Próximos pasos

La 0.2.0 quedó **cerrada en lo funcional** con A1–A7 hechos y **135 targets**.
Lo que sigue, en orden de dependencia:

1. **A8 — Redimensionar paneles con mouse.** Es la única pieza local pendiente,
   pero es un cambio de modelo: ratios por tab, `compute_layout`, formato nuevo
   en `layout_store` y compatibilidad. No es un gesto suelto.
2. **D1 — Publicar 0.2.0.** Remote + `gh auth`, tag `v0.2.0`, workflow y
   borrador; después binarios/checksums y verificación manual Windows.
3. **B1/B2 — Claude Code y Codex.** Necesitan sesiones reales de cada agente y
   una decisión sobre hooks; B4 necesita `gh auth`; C1 una segunda máquina.

A8 puede esperar a después de publicar; no bloquea el release.
