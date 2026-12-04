# 0148 — Compatibilidad de versiones

Fecha: 2026-12-04
Estado: implementado; verificado y commiteado en `5831c3d`

## Contexto

El daemon es de larga vida: sobrevive a los clientes, a un upgrade de la CLI y a
un reinicio del mux. Hasta ahora nada en el cable decía qué versión hablaba cada
lado, así que un daemon viejo y una CLI nueva (o al revés) sólo se descubrían
cuando un método fallaba. El protocolo tampoco tenía un número que permitiera
rechazar a un cliente futuro sin ejecutar nada.

La pieza debía versionar el protocolo sin romper clientes existentes, detectar al
arrancar qué daemon hay y ofrecer un diagnóstico de sólo lectura para el
operador.

## Decisión

1. **`PROTOCOL = 1`** en `harpe-client/src/protocol.rs`: es el cable actual. Un
   campo aditivo en una respuesta no sube la versión; sólo un cambio incompatible
   lo haría.
2. **`server.info`** responde
   `{ok, version, protocol, pid, sessions}`; `ping` suma `version` y `protocol`.
   El campo `protocol` se agrega **sólo a respuestas objeto**:
   `session.list` es un array y queda intacto para los clientes viejos.
3. **Gate en las requests por `v`:** ausente o `<= 1` ejecuta; `> 1` devuelve
   `protocolo del cliente {n} > 1 soportado; actualizá el daemon de Harpe` sin
   ejecutar; un `v` no entero responde `v debe ser un entero`. La ausencia de `v`
   significa legacy y se acepta.
4. **Handshake del cliente:** 500 ms contra `server.info`.
   - `Compatible` si el daemon habla `<= 1`.
   - `DaemonNewer { protocol }` es error duro en el mux:
     `el daemon habla protocolo {n} y esta CLI entiende hasta 1; actualizá la CLI o reiniciá el daemon`.
   - `Legacy` si el método no existe o vence el timeout; el mux avisa
     `aviso: daemon anterior a 0.2.0 (sin versión); si algo falla, reinicialo con la CLI actual`,
     con ` · no respondió a server.info` si fue timeout.
   - Cualquier otro error se propaga.
5. **`harpe compat`** es de sólo lectura (`--pipe`, `--dir`, `--text`): JSON
   `harpe-compat/v1` con `binary`, `protocol`, `daemon.state`
   (`none|legacy|version|newer`), `daemon.version`, `daemon.protocol` y
   `files.layout`/`files.ratios` (`missing|v1|unknown|invalid`). Sale 0 salvo
   `newer`, que sale 1 después de imprimir el reporte. No escribe.
6. **Compatibilidad declarada:** comandos y flags del README y el JSON de
   `server`, `delegate`, `workflow` y `tasks` se consideran estables. Los textos,
   la ayuda y el orden pueden cambiar. Un flag documentado se retira en una
   versión menor que lo anuncie.

## Alcance explícito

- Sin teclas nuevas en el mux; sin dependencias, daemon nuevo ni protocolo
  paralelo.
- No se agregó `v2` de layout ni un marco de migración: el layout actual sigue en
  `harpe-mux-layout/v1` y un `schema` desconocido se rechaza sin reescribir.
- `session.list` conserva su forma de array; un cliente viejo lo deserializa
  igual.
- `compat` no escribe, no crea archivos y no arranca nada.

## Tests

- `harpe-client` 28/28, incluida la clasificación de handshake y el gate de `v`.
- `compat` 4/4: binario/protocolo, daemon ausente/legacy/nuevo, archivos
  `missing`/`v1`/`unknown`/`invalid` y el reporte de texto.
- La lib de `harpe-tui` pasa a 190/190 y `verify-all` a **140/140**; `fmt`,
  clippy `-D warnings` y build release limpios.

## Verificación (Windows, 2026-12-04)

- Se compiló el tag `v0.1.0` para tener un binario viejo real. CLI viejo contra
  daemon nuevo: `server list` y `server new` funcionan e ignoran `protocol`.
  CLI nuevo contra daemon viejo: `compat` lo reporta `legacy` y el mux avisa y
  abre.
- Tester confirmó arrays sin `protocol`, archivos `v1`/`v2`/roto, ausencia de
  daemon y ausencia de escrituras.
- **No** se probó un daemon fake con protocolo 2 ni un `v` por pipe crudo; los
  unitarios cubren esos caminos.
- `verify-all` 140/140.

## Consecuencias y límites

- Una CLI nueva detecta un daemon futuro antes de usarlo; un daemon nuevo acepta
  clientes viejos porque el campo extra es aditivo y `session.list` no cambió.
- `harpe compat` da un diagnóstico único de binario, daemon y schemas sin tocar
  nada.
- **El timeout de `compat` se reporta como `legacy`:** un daemon ocupado puede
  parecer viejo.
- **`compat` clasifica el `schema` declarado, no valida el cuerpo entero** del
  archivo.
- **No hay `v2` de layout** ni migración inventada; si una pieza futura la
  necesita, se implementa en esa pieza.
- La prueba con binarios publicados no existe: se usó el tag compilado local.
- El aviso de daemon legacy aparece una vez por corrida del mux.
- Sin red no se pudieron correr `cargo audit`, licencias transitivas ni
  `cargo deny`; queda declarado.
