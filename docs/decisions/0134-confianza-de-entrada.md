# 0134 — Confianza de entrada

Fecha: 2026-12-03
Estado: implementado; verificado y commiteado en `628a77c`

## Contexto

El mux ya pedía una confirmación antes de reenviar la primera tecla a un panel
delegado con token, y `0128` agregó la cola de mensajes. La cola no pasaba por el
mismo gate: un mensaje encolado podía escribir en un panel sin la confirmación
que sí pedía el teclado. El FODA 12.1 señaló además que el operador no tenía
forma de decir «este panel puede trabajar solo un rato» sin bajar la guardia
para siempre.

Harpe sólo gobierna la **entrada** que reenvía: no ve ni controla los permisos
internos del agente, no instala hooks y no parsea su diálogo. Un panel humano
nunca se gatea.

## Decisión

1. **Tres niveles por panel delegado, en memoria.** `panel_trust.rs` define
   `Level { Manual, Assisted, Autonomous { until: Instant } }`; el default sigue
   siendo `Assisted`, que es el comportamiento previo. Un panel humano no tiene
   nivel y no se gatea.
2. **Qué permite cada nivel:**
   - `Assisted`: la primera tecla o el primer texto piden; tras `y` el panel queda
     desbloqueado.
   - `Manual`: texto y teclas normales pasan si está desbloqueado, pero `Ctrl+C`,
     `Ctrl+D`, `Ctrl+Z`, `Esc` y cualquier `Char` con CONTROL piden SIEMPRE,
     aunque esté desbloqueado. Es más estricto que el default, no más laxo.
   - `Autonomous { until }`: permite teclas y texto antes de `until`; al llegar,
     cae a `Assisted` y avisa.
3. **`Prefijo+Y` sobre el panel enfocado**, sin otro overlay: desde `Assisted`
   abre la confirmación `¿pase de 15 min para <label>? y/N`; `y` sube a
   `Autonomous` 15 min y `n`/`Esc` no cambia. Desde `Autonomous` baja a
   `Manual`; desde `Manual`, a `Assisted`. En humano avisa
   `la confianza es para paneles delegados`; sin token,
   `sin token no se puede habilitar` (defensa: la poda suele quitar el panel).
4. **Badge en el título:** `[pase 14m]` con los minutos restantes redondeados
   hacia arriba, o `[manual]`; `Assisted` no lleva badge. Los avisos
   `confianza: <label> autónomo 15 min`, `... volvió a asistido`,
   `... manual` y `... asistido` entran al historial de `0108`; no hay archivo.
5. **El gate cubre teclado y texto.** El teclado usa `Payload::Keys`; la cola y
   la difusión usan `Payload::Text` y la misma decisión. Un pase libera una cola
   que estaba declinada (`set_level` limpia `declined`); un `n` en la cola deja
   el mensaje y no vuelve a preguntar hasta un nuevo intento o transición.
   `sent_in_idle` sigue evitando el doble envío.
6. **`observe` conserva lo que sigue vivo:** los niveles, desbloqueos y rechazos
   sobreviven para los paneles delegados que siguen adjuntos y se limpian para
   los que desaparecen. No hay herencia entre paneles, tabs ni corridas.
7. **Aviso de poda corregido:** `1 panel delegado sin token: omitido` y
   `1 panel ya no vivo: omitido` en singular, con los plurales intactos.

## Alcance explícito

- Una tecla nueva (`Y`); sin `--json`, dependencias, daemon, protocolo, detector
  ni cambios de tokens.
- **No son permisos del agente:** Harpe no ve reglas por comando, ruta o
  herramienta; el agente conserva su propio sistema de permisos.
- Sin hooks, sin parseo del diálogo, sin niveles globales, por proyecto o por
  archivo.
- Sin herencia entre paneles, tabs o corridas; 15 minutos fijos y sin
  notificación de sistema.
- La confianza vive en el mux y muere con él.

## Tests

- `trust` 5/5: ciclo de niveles y confirmación del pase.
- `panel_trust` 9/9: `Manual` pide controles aun desbloqueado, texto y teclas
  normales pasan, `Autonomous` expira, `observe` limpia paneles idos y humano no
  hereda.
- `queue` 7/7 y `broadcast` 5/5: la cola y la difusión pasan por el gate, el
  declive no re-pregunta y el pase lo libera.
- La lib de `harpe-tui` pasa a 115/115 y `keys_cli` sigue en 3/3.
- `verify-all` pasa de 123 a 124 targets y queda en verde.

## Verificación (Windows, 2026-12-03)

- PTY real: ciclo con `Y` y badge 15→14→12m; el pase permite tecla, `Esc`,
  `Ctrl+C`, cola y difusión; en manual los controles piden siempre; una cola
  bloqueada no envía y `n` no re-pregunta; el pase libera una cola declinada; un
  humano recibe el aviso; una nueva delegación conserva el pase y un panel muerto
  no lo hereda; 80 y 118 columnas.
- La expiración real de 15 minutos no se forzó en PTY: queda cubierta por tests
  con reloj inyectado y por el aviso.
- `verify-all` 124/124; `fmt`, `clippy -D warnings` y `build --release` en verde.

## Consecuencias

- El operador puede dar un pase temporal sin bajar la guardia para siempre, y
  volver a manual cuando quiera más fricción, no menos.
- La cola deja de ser una puerta lateral: teclado, cola y difusión comparten la
  misma decisión de confianza.
- El badge hace visible el nivel sin abrir otro overlay y el pase expira solo.
- El alcance sigue siendo honesto: es entrada reenviada por Harpe, no permisos
  del agente; las reglas internas del agente quedan fuera.
- La confianza es efímera y por panel: reiniciar el mux o cerrar el panel la
  borra.
