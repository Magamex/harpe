# 0153 — Routing proporcional

Fecha: 2026-12-04
Estado: implementado; verificado y commiteado en `6e18a7e` y `bbcb0b3`

## Contexto

O1 mostró el paso, O2 el proveedor declarado y O3 el candidato con su acuse por
panel. Faltaba unir esas piezas: dado el nivel de revisión y el tamaño de la
tarea, ¿conviene un `worker` o un `reviewer`, y con qué proveedor declarado?

O4 agrega esa sugerencia determinista. No ejecuta el paso, no llama al endpoint
y no cambia el agente: sólo elige un rol y muestra el proveedor que el archivo
declara. El nivel ya incorpora el riesgo; el tamaño sólo inclina el caso `medio`
y el caso sin nivel.

## Decisión

1. **`providers.json` v2 con roles.** `harpe-providers/v2` agrega `roles`
   opcional con `worker` y `reviewer`; cada rol acepta `kind`, `model` y
   `endpoint` como las entradas de O2. `load` sigue aceptando v1 sin `roles`;
   `roles` en un v1 invalida el archivo y v3 se rechaza con
   `proveedor inválido: schema`. Un rol inválido no tumba el archivo: conserva su
   estado y su motivo por entrada. Un binario 0.2.0 que sólo conoce v1 mostraría
   `proveedor inválido: schema` con un v2; es una degradación visible y 0.2.0 no
   está publicada.
2. **Resolución por rol.** `worker` = panel → `roles.worker` → `default` →
   `sin declarar`. `reviewer` = **sólo** `roles.reviewer`; si falta dice
   `reviewer sin declarar` y no cae al default. Un rol inválido dice
   `<rol> inválido: <motivo>` y tampoco usa el default. Si reviewer y worker
   resuelven el mismo `kind`, `model` y `endpoint`, la línea avisa
   `mismo modelo que el worker`.
3. **Tamaño con fuente explícita.** Para un delegado, la última línea
   `apply`/`launch` del audit guarda `task` y el worktree del panel identifica la
   fila; `ListRow.task` lo expone de forma aditiva. Se lee el `TaskDoc.size`.
   Sin `task` en el audit (o en un panel humano) se usa la **única** tarea
   abierta (`pending` no vacío) del proyecto. Con varias:
   `sin dato (N tareas abiertas)`; con ninguna: `sin dato`; con una tarea
   inexistente: `sin dato (tarea <id> no encontrada)`. No se elige “la más
   nueva”. Cuando el tamaño es `grande`, el descriptor nombra la tarea y la
   fuente: `(tarea <id>, delegación|proyecto)`.
4. **Tabla determinista.** Alto → reviewer. Medio + grande → reviewer. Medio +
   chica o sin dato → worker. Pasivo → worker (nunca reviewer). Sin nivel +
   grande → reviewer. Sin nivel + chica o sin dato → worker. El nivel manda; el
   tamaño sólo inclina `medio` y el caso sin nivel.
5. **Línea `routing:` en `e`.** Va en el detalle después de RDD:
   `routing: <rol> · <kind>/<model> · <clase> (<endpoint>) · <nivel/tamaño>` en
   ancho, con el endpoint sólo si existe. En angosto omite clase y endpoint y
   recorta el modelo antes que el nivel; si aun así no entra, cae la fuente del
   tamaño y después el proveedor. El rol y el nivel nunca se cortan. Un rol
   inválido muestra `routing: <rol> inválido: <motivo> · <nivel/tamaño>`; el
   motivo se conserva entero salvo que ni siquiera entre con el nivel, y en ese
   último caso se recorta al final.
6. **Sólo sugerencia.** `routing` no cambia `workflow next`, `NextStep`, la copia
   de `y` ni `K`, y no escribe ni ejecuta nada. `K` sigue mostrando sólo la
   declaración del proveedor, sin filas de routing.

## Alcance

- Sin teclas nuevas, sin dependencias, sin daemon ni protocolo. El único contrato
  nuevo es `harpe-providers/v2` con `roles`; v1 sigue siendo válido.
- Routing se calcula para los paneles del tab activo con perfil encendido y se
  muestra sólo en el detalle de `e`. Un perfil `off` no muestra la línea.
- El nivel sale de la revisión ya observada por panel; si no hay nivel (review
  off o sin candidato), la tabla usa el caso `sin nivel`.
- El tamaño sale de la tarea del audit o de la única tarea abierta del proyecto;
  no se inventa ni se elige la más nueva.
- No hay O5: esta pieza cierra el eje O. Después quedan publicar (D1), Windows y
  D2.

## Tests y verificación (Windows, 2026-12-04)

- `routing` 4/4: tabla completa, reviewer sin default, tamaños y fuentes,
  inválidos/mismo modelo y anchos. `flow` 4/4, `providers` 4/4, `rdd_view` 4/4,
  `rdd` 6/6 y `delegate_list` 4/4.
- La lib de `harpe-tui` pasa a 229/229 y `verify-all` a **145/145**. `fmt`,
  clippy `-D warnings` y build release quedan limpios.
- PTY real: v2 `medio` + `grande` → reviewer con `llamacpp/qwen-32b`; `pasivo` →
  worker; sin reviewer → `reviewer sin declarar`; tres tareas →
  `sin dato (3 tareas abiertas)`. Un delegado con audit `task: t2` (chica
  cerrada) → worker; sin `task` cae al proyecto.
- Un rol inválido a 80 muestra `campo no permitido`; el mismo modelo avisa;
  `workflow next` no incluye routing, `K` no suma filas, `y` queda intacto y el
  hash de `.harpe` no cambia. Perfil `off` no muestra línea.

## Consecuencias

- `e` reúne estado, paso, candidato y ahora una sugerencia de rol/proveedor
  proporcional al nivel y al tamaño; la persona sigue decidiendo.
- `reviewer` es deliberadamente independiente: no hereda el default y avisa si
  comparte modelo con el worker.
- El tamaño deja de ser implícito: se ata a la tarea del audit o a la única tarea
  abierta, y dice cuándo no hay dato.
- El esquema v2 es aditivo y local; un v1 sigue funcionando y un binario viejo
  degrada de forma visible, sin migración.
- La fase ODD/RDD queda completa con O1–O4; el siguiente trabajo es publicar y
  el paquete Windows.

## Límites

- **No conoce la calidad ni el contexto del modelo.** El routing es una tabla
  sobre el nivel y el tamaño; no mide capacidad, tokens, latencia ni calidad.
- **No ejecuta ni cambia el agente.** No arranca un modelo, no inyecta entorno y
  no modifica `workflow next`, `y` ni `K`.
- **El tamaño es de la tarea, no del trabajo real.** Una tarea marcada `grande`
  puede ser chica en la práctica; sin tarea o con varias, el routing queda en
  `sin dato`.
- **Reviewer no hereda el default.** Si no hay `roles.reviewer`, no hay
  sugerencia de reviewer aunque exista un proveedor por defecto.
- **La línea depende del ancho.** A 62/60 interiores, con un rol inválido y un
  motivo largo, el tamaño puede reducirse a `nivel medio`; a 64 aparece
  `medio, grande`. A 80 un modelo de 13 caracteres puede recortarse 1–2
  (`qwen2.5-co…`) porque la línea completa mide 78. El rol, el nivel y el estado
  no se cortan.
- **La forma larga no siempre entra.** `e` topa en 88 columnas, así que
  `nivel …, tamaño grande (tarea …)` puede no alcanzarse; la forma compacta
  `medio, grande (t1, proyecto)` conserva la fuente. No es un fallo.
- **v2 no lo entiende un binario 0.2.0.** Mostraría `proveedor inválido: schema`;
  la compatibilidad hacia atrás es de v1, no de v2.
- **Sin modelo real probado.** No se verificó que el endpoint exista ni que el
  modelo declarado responda; O4 no lo llama.
