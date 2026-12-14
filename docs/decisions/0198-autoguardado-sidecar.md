# 0198 — Autoguardado del sidecar de sesiones

Fecha: 2026-12-14
Estado: implementado; commiteado en `aeeaf3b` + `24bbab1` + `2fb5bab`

Base: `8b78399` (0.34.0 publicada).

## Contexto

La 0.32 sumó `mux-last.json` (`harpe-mux-last/v1`) con `cwd`, comando y título de
las sesiones humanas vivas, pero se escribía sólo con `Prefijo+s`. El mux podía
estar horas abierto y morir sin esa foto: las sesiones quedaban en memoria del
daemon y, al reiniciar, no había con qué reabrirlas. El sidecar existía para el
caso “se cayó el mux”, y justo en ese caso no se escribía.

La pieza no puede ser escribir en cada cambio sin más: el archivo se reemplaza
con backup y rename, y hacerlo por cada tecla o cada poll sería I/O y backups
constantes. Hacía falta una condición barata y una política para lo que ya no
está vivo.

## Decisión

### 1. Opción B: fusión con TTL, no reemplazo

Reemplazar el archivo con las vivas (lo que hace el manual) pierde una sesión en
el mismo momento en que se cierra, que es justo cuando alguien puede querer
reabrirla después de un reinicio. La opción B fusiona el set vivo con el archivo
previo por `id` (el vivo gana) y conserva las cerradas **7 días** (`KEEP_SECS`).

El TTL acota el archivo y evita que el sidecar se vuelva un historial eterno:
una entrada vencida deja de ser candidata a reabrir, y lo que queda afuera no se
puede reabrir de todos modos sin una entrada.

### 2. Firma barata y siembra sin escritura

Una vez por poll de estado (1 s), el mux compara una firma en memoria: ids,
`cwd`, comando y título de las humanas vivas no delegadas, en el orden del árbol
y con los ids sueltos ordenados. Los valores se sanean igual que al guardar
(título sin controles y recortado, comando fuera de topes como cadena vacía),
para que un carácter de control o un rehash del mapa no parezcan un cambio.

La primera observación **siembra** y no escribe: arrancar el mux no debe tocar el
disco sin un cambio real. Lo que haya de diferencia con el archivo entra en la
próxima escritura (un cambio o una salida limpia). La misma firma no escribe; un
cambio escribe **una** vez y actualiza la firma, así que dos polls seguidos con el
mismo cambio no duplican la escritura.

### 3. Flush al salir

`Prefijo+d` (detach), `Prefijo+q` (quit) y la salida por “no queda ningún panel”
(`empty_tree_exit`) escriben el sidecar antes de terminar. El poll tiene una
ventana de ~1 s y la salida no debe depender de que el último cambio haya caído
del lado bueno. `empty_tree_exit` era un `bail!` que salía sin pasar por el
guardado; ahora escribe primero y después sale.

### 4. TTL desde el cierre

Una entrada que estaba viva en la observación anterior y ya no está se estampa
con la hora actual (`saved_at = now`): su TTL de 7 días corre desde el cierre.
Sin esto, una sesión viva durante días se habría descartado al cerrarla, porque
su `saved_at` era viejo. Las que ya estaban cerradas antes de esta corrida
conservan su `saved_at` y caducan por él.

### 5. Sólo el sidecar, y fallo silencioso

El autoguardado escribe `mux-last.json`, nada más: no toca layout ni ratios (la
geometría no cambió y no hace falta otro backup), usa el mismo guard y el mismo
backup que el manual, y publica con temporal+rename para que matar el mux no deje
el archivo a medias. Un fallo se descarta con `let _ =`: es una comodidad de
fondo, no una razón para cortar el mux.

### 6. La asimetría con el manual, declarada

`Prefijo+s` sigue siendo una foto explícita de los tres archivos y **no fusiona**:
guarda las vivas y descarta las cerradas. Es una acción del operador sobre lo que
hay ahora; fusionar ahí sorprendería (¿por qué reaparecen sesiones que ya no
están?). El autoguardado no es una acción y por eso fusiona. La asimetría queda
documentada como límite, no como bug.

### 7. Topes y vacío

Los topes de 50 entradas y 64 KiB se aplican **después** de fusionar y los
descartes se cuentan igual que en la captura, aunque el automático es silencioso
y no los muestra. Un set vivo vacío no borra el archivo: las cerradas siguen su
TTL. Las delegadas no entran ni a la firma ni a la captura; un archivo editado a
mano no se puede filtrar por delegación porque el formato no guarda la marca.

## Alcance

- Autoguardado en el mux, fusión y TTL en `mux_last`, flush en las salidas y el
  guardado manual intacto.
- Sin endpoint, flag, schema ni protocolo nuevos; `serve` sigue sin escribir.
- Fuera de alcance: historial de sesiones, reabrir delegadas, cifrado del archivo
  y guardar el contenido de la pantalla.

## Tests y verificación (Windows, 2026-12-14)

- `mux_last`: la firma siembra sin escribir, no repite con la misma firma,
  escribe una vez por cambio, es estable ante el orden del mapa y los valores
  saneados, e ignora delegadas y muertas; la fusión conserva una cerrada hasta el
  TTL, el vivo gana por `id`, la recién cerrada se estampa con la hora del cierre
  (y sigue viva al cumplir 7 días, se va al siguiente segundo) y los topes se
  aplican después de fusionar; un set vacío no borra el archivo.
- `mux_run`: el autoguardado escribe sólo el sidecar (sin layout ni ratios), se
  fusiona con el archivo previo y no borra nada con cero vivas; el manual sigue
  escribiendo los tres.

## Consecuencias

- Un mux que se cae ya no se lleva las sesiones: el último cambio quedó escrito y
  el reinicio puede reabrirlas.
- Las cerradas se pueden recuperar durante una semana sin que el archivo crezca
  sin límite.
- El costo es un `stat`/comparación en memoria por poll y una escritura por
  cambio, no por segundo.

## Límites

- **El manual no fusiona.** `Prefijo+s` descarta las cerradas; el automático las
  conserva. Si el operador guarda a mano, pierde esa historia.
- **Ventana de ~1 s.** Una sesión creada y cerrada entre el último poll y la
  salida puede no quedar registrada.
- **Una viva al arrancar** no se guarda hasta un cambio o una salida limpia: la
  primera observación sólo siembra.
- **El formato no guarda la delegación.** Un `mux-last.json` editado a mano con
  una delegada no se puede filtrar.
- **El TTL corre por `saved_at`**, que se actualiza al escribir; una entrada
  vieja de otra versión puede caducar antes de los 7 días desde su cierre real.
- **Sin autoguardado con el mux cerrado.** Lo que cambie en el daemon mientras el
  mux no corre se registra en la próxima escritura de la próxima corrida.
