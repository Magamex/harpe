# 0150 — Proveedor local declarado

Fecha: 2026-12-04
Estado: implementado; verificado y commiteado en `4905f30` + `fb54c75`/`b4fbfdf`

## Contexto

O1 mostró el siguiente paso de cada panel, pero el proveedor local seguía
invisible: el cockpit no decía qué motor ni qué modelo se habían elegido para un
panel. En un producto agnóstico de agente y modelo, con LLM locales como caso de
primera clase, esa ausencia obliga a recordar la configuración fuera de Harpe.

O2 debía hacer visible el proveedor **declarado** sin convertirse en un cliente
de inferencia. La tentación era agregar el campo a `.harpe/profile.json`, pero
ese archivo usa `deny_unknown_fields`: un campo nuevo obligaría a subir a
`harpe-profile/v2` y a migrar. La alternativa fue un sidecar independiente, de
sólo lectura, que no toca el perfil ni el protocolo.

## Decisión

1. **Sidecar `.harpe/providers.json`.** Schema `harpe-providers/v1`; raíz
   `{schema, default?, panels?}`. No se agrega nada a `profile.json`, no hay
   migración y el archivo no se reescribe. Si falta: `sin declarar`; si el JSON
   es ilegible: `proveedor inválido: json`; si el schema no es el declarado:
   `proveedor inválido: schema`.
2. **Entradas mínimas.** Cada entrada admite sólo `kind`, `model` y `endpoint`
   (opcional). `kind` y `model` son obligatorios y se recortan; `kind` se
   normaliza a minúsculas. Un campo extra —`label`, `api_key`, `token`, …— da
   `campo no permitido`; un secreto en un campo permitido da `parece un
   secreto`. Los errores son **por entrada** y nunca repiten el valor: una
   entrada rota no tumba el archivo ni las demás.
3. **Validación del endpoint.** Se acepta sin scheme o con `http`/`https`; se
   rechazan otro scheme, espacios, host vacío y corchetes IPv6 desbalanceados
   con `endpoint inválido`. No se resuelve el nombre ni se abre un socket.
   `kind`/`model` vacíos dan `kind vacío`/`modelo vacío`; un `kind` fuera de la
   lista conocida se muestra como `desconocido` sin repetir el token crudo.
4. **Overrides por panel.** Una clave con el id completo gana; si no, se acepta
   un id8 exacto de 8 hex (sin distinguir mayúsculas). Dos claves id8 en
   colisión dan `id8 ambiguo`: se usa el `default` si es válido y, si no, la
   entrada es inválida. No hay claves por nombre de tab ni por etiqueta.
5. **Clasificación local y léxica.** Sin DNS, sin socket y sin HTTP:
   `loopback` (localhost, 127/8, ::1), `lan` (10/8, 172.16/12, 192.168/16,
   169.254/16, fe80::/10, fc00::/7, `.local`, `.lan`), `remoto` (IP pública),
   `hostname sin resolver` (hostname que no es IP), `no utilizable` (0.0.0.0,
   ::, [::]) y `sin endpoint`. Una ruta se ignora para la clase; sin scheme se
   clasifica igual y `K` anota `(sin scheme)`. La etiqueta nombra la clase, **no**
   la privacidad: `lan` puede salir de la máquina.
6. **Dónde se ve.** En `e`, una línea del detalle:
   `proveedor: ollama/qwen2.5-coder · loopback (127.0.0.1:11434) · declarado` en
   ancho (>= 76 celdas) y sin el endpoint en angosto. En `K`, una nota debajo del
   header —no una fila de la tabla— con `proveedor: <kind>/<model> · <clase> ·
   declarado` y `endpoint: <endpoint> (sin scheme)`; entra a 62/80/120. No
   aparece en el título del panel ni en `profile show`. Se sigue mostrando con
   perfil `off`, sin sesión o con la sesión cerrada.
7. **Es una declaración, no una ejecución.** Harpe no llama al endpoint, no
   arranca ni reinicia agentes, no inyecta variables de entorno, no cambia el
   modelo, no mide latencia ni tokens, no valida que el modelo exista y no sabe
   qué modelo usa realmente el agente. Tampoco escribe: el sidecar se lee una vez
   al arrancar el mux.

## Alcance

- Sin teclas nuevas, sin comandos ni CLI `providers`, sin dependencias, sin
  daemon ni protocolo nuevos. La lectura se integra en `e` y `K`.
- El único archivo de configuración nuevo es `.harpe/providers.json`.
  `profile.json` no cambia y no hay `harpe-profile/v2` ni migración.
- No hay `label`: la etiqueta visible es `kind/model`, y un `kind` desconocido se
  reduce a `desconocido`.
- La declaración se resuelve por id completo, id8 o `default`; no por nombre de
  tab, título o etiqueta del agente.
- El archivo se lee una vez al arrancar el mux; un cambio posterior no se
  recarga con `r`, hay que reiniciar el mux.
- Nada se escribe, se corrige ni se completa: un archivo inválido se informa tal
  cual y se deja intacto.

## Tests y verificación (Windows, 2026-12-04)

- `providers` 4/4: el detalle de `e` muestra la declaración, la nota de `K`
  aparece en dos líneas, sin archivo el estado es `sin declarar`, y un archivo o
  una entrada inválida se reportan sin escribir (hash del árbol intacto).
- La lib de `harpe-tui` pasa a 210/210: precedencia de `default`/`panels`, id
  completo sobre id8, colisión `id8 ambiguo`, errores por entrada, clasificación
  de loopback/LAN/remoto/hostname/no utilizable/sin endpoint, anchos de `e` y
  valores de `K`.
- `verify-all` pasa a **142/142**. `fmt`, clippy `-D warnings` y build release
  quedan limpios.
- PTY a 62, 80 y 120 columnas con `default`, override LAN, hostname, `0.0.0.0`,
  sin endpoint, sin declarar, archivos inválidos y perfil `off`.
- Sin red: la clasificación no resuelve nombres ni abre sockets. El hash de
  `.harpe` queda igual antes y después de abrir `e`/`K`.
- No se probó un modelo real: O2 no lo llama ni comprueba que exista.

## Consecuencias

- El cockpit muestra el proveedor local declarado y su clase sin salir del mux;
  O2 queda cerrado y el LLM local deja de ser invisible.
- La declaración vive en un archivo plano y reversible, separada del perfil, sin
  romper `harpe-profile/v1`.
- Un error de una entrada no oculta las demás y nunca repite el valor rechazado,
  así que el archivo puede compartirse sin filtrar el contenido inválido.
- La etiqueta `declarado` es deliberadamente distinta de `verificado`: Harpe
  declara lo que el archivo promete, no lo que el endpoint responde.
- Siguiente pieza del eje: O3 (RDD: congelar, revisar y acusar). O4 (routing
  proporcional) puede usar esta declaración como insumo, pero no la ejecuta.

## Límites

- **No es una verificación.** `declarado` no significa alcanzable, disponible ni
  correcto; no hay health check, latencia, tokens ni prueba del modelo.
- **No se resuelven hostnames.** Un nombre se clasifica `hostname sin resolver`
  aunque exista; una IP pública se etiqueta `remoto` sin conectarse.
- **`lan` no es privacidad.** La etiqueta describe el rango léxico; el tráfico
  puede salir de la máquina y Harpe no lo controla.
- **El archivo se lee una vez al arrancar.** Editar `providers.json` con el mux
  abierto no cambia `e`/`K` hasta reiniciarlo; `r` no recarga proveedores.
- **No hay CLI ni `label`.** No se puede consultar el sidecar desde un comando
  dedicado ni poner un nombre humano; sólo `e` y `K` lo muestran.
- **La detección de secretos es heurística.** Un secreto partido, codificado o
  camuflado puede pasar; el archivo es texto plano y Harpe no lo cifra.
- **La clasificación es léxica.** IPv6 sin corchetes, puertos raros o formas no
  previstas pueden caer en `hostname sin resolver` o `endpoint inválido`; no hay
  parser de URL completo.
- **No se sabe qué modelo usa el agente.** La declaración puede diferir del
  modelo real; Harpe no inyecta entorno ni cambia la configuración del agente.
- **No hay prueba con un endpoint real.** Sin red no se verificó que un modelo
  local responda; queda fuera del alcance de O2.
