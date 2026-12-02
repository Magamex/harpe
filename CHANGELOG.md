# Changelog

Todos los cambios notables de Harpe se documentan en este archivo.

El formato sigue [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/) y
el proyecto usa [Versionado Semántico](https://semver.org/lang/es/).

## [0.1.0] — 2026-12-02

Primera versión pública. Harpe está en MVP fase 1: no es apto para producción y
no publica binarios; se compila desde el código.

### Añadido

- **Servidor y PTY.** Daemon local sobre pipe, sesiones persistentes que
  sobreviven al cliente, `attach`, estadísticas, apagado ordenado y un único
  binario `harpe`.
- **Mux.** Paneles por sesión, tabs y workspaces, prefijo `Ctrl+B`, mouse, ciclo
  de layouts, panel de recursos, búsqueda en scrollback, copia de id/comando,
  ayuda, avisos efímeros e historial de avisos con detalle.
- **Organización del mux.** Mover el panel enfocado entre tabs y workspaces,
  reordenar el tab activo, renombrar tabs y workspaces, y crear un workspace
  nuevo con el panel enfocado.
- **Supervisión de agentes.** `harpe agents` con estado detectado, decisión
  pendiente, recursos del árbol de procesos, scrollback y notificaciones.
- **Flujo de proyecto.** Memoria en Markdown, tareas proporcionales, recibos de
  checks, estados derivados (`workflow state`, `next`, `handoff`, `prompt`),
  instrucciones por contexto, guardarraíles con deshacer, skills con convención
  verificada, revisión por niveles y perfil por panel.
- **Delegación.** Motivos nombrables, candidato real del working tree, selección
  de rutas y tarea en el formulario, worktree aislado, panel delegado con token,
  listado e inventario navegable, retiro desde el mux y desde el daemon,
  veredicto humano con nota, limpieza de residuos, rollback de `apply` y poda de
  inscripciones huérfanas de git.
- **Documentación.** README, guía de inicio paso a paso, CHANGELOG y las
  decisiones de diseño en `docs/decisions/`.

### Cambiado

- Primera versión pública: no hay cambios incompatibles previos que documentar.
- El release no incluye binarios ni instalador; la compilación es
  `cargo build --release`.

### Corregido

- El renderer no repinta instantáneas con versión anterior
  (`frames_skipped_stale`), lo que elimina el parpadeo y el test de overlay con
  timing frágil.
- Las líneas `remove` dejan de contar como delegaciones fantasma en
  `delegate value`.
- `delegate remove` limpia un residuo vacío sin `.git` cuando el audit registra
  la ruta, sin borrado recursivo.

### Calidad

- Suite de 110 targets con `fmt`, `clippy -D warnings`, `build --release` y
  `verify-all` en verde.
- Soak del flujo de delegación de 20 minutos con 4 agentes y de 60 minutos con 6
  agentes, ambos `OK` sin deriva de memoria, sesiones ni worktrees.
- CI en Windows, macOS y Linux para formato, clippy, tests y build de release.

### Notas

- MVP fase 1, no producción.
- Windows con OpenCode es la plataforma verificada a mano; macOS y Linux pasan
  CI, pero la verificación manual queda pendiente.
- Sin binarios publicados ni instalador en este release.
