# 0191 — PR y checks de GitHub en la home

Fecha: 2026-12-11
Estado: implementado; verificado y commiteado en `deb2eeb` + `fbb74a4`/`132cea2`

## Contexto

La home de 0.27 ya reunía proyectos, sesiones, diff, flujo, bandeja y routing,
pero no el estado del PR que se está revisando. Para saber si un cambio tiene
checks verdes o una revisión pendiente había que salir a `gh` o al navegador.

Traerlo al cockpit exige la primera salida a internet desde `serve`. Por eso el
diseño no podía ser un fetch silencioso: necesitaba un gate explícito, un
esquema versionado, un presupuesto duro y un vocabulario de errores que no
filtrara detalles del remoto.

## Decisión

1. **Endpoint propio y versionado.** `GET /api/github` responde
   `harpe-github/v1` con `schema`, `generated_at`, `gated`, `truncated`,
   `partial` y `projects`. Cada fila lleva `id`, `state` y, cuando hay PR,
   `pull` con `number`, `title`, `draft`, `review` y `checks`
   (`state`, `ok`, `fail`, `pending`, `skip`, `total`, `truncated`). Siempre es
   HTTP 200: los fallos viajan en el JSON.
2. **Una llamada GraphQL batcheada.** `report` arma hasta ocho alias
   (`p0..p7`) en una sola `gh api graphql`, con una llamada por request, no una
   por proyecto. La medición que motivó el batch: dos repos secuenciales tardaban
   1,18–1,25 s contra 0,63–0,82 s del batch. El PR es el abierto más reciente:
   `states: OPEN, first: 1, orderBy: {field: UPDATED_AT, direction: DESC}`.
3. **Gate opt-in.** `--allow-github` está apagado por defecto. Sin el flag el
   endpoint devuelve `gated: true`, no invoca a `gh` y la home muestra
   `github: off`. Es la primera salida a internet de `serve` y por eso el default
   no es “sólo lectura”: es “sin red hasta que el operador lo pida”.
4. **Presupuesto y caché.** El presupuesto global es 2,5 s; la resolución de
   cada remoto tiene 300 ms y el proceso `gh` 2 s. La fase de elegibilidad
   (`git config` por proyecto) tiene un sub-presupuesto propio de 500 ms y quedan
   50 ms reservados para cerrar el reporte; el total, los 2 s de `gh` y el tope de
   ocho proyectos no cambian. La respuesta se cachea 60 s y
   `?refresh=1` fuerza una lectura. Un proyecto que no entra queda `deadline` y
   el reporte se marca `partial`; nunca alarga la request. Los checks se topan a
   20 contextos y `truncated`/`pageInfo` lo declaran.
5. **Vocabulario fijo de errores.** Cada fila usa `ok`, `sin gh`, `sin sesión`,
   `sin repo`, `sin remoto`, `sin permiso`, `rate`, `deadline` o `error`. Un
   error de nivel superior (rate o permiso) habla por todos los alias; un
   `NOT_FOUND`/`FORBIDDEN`/`INSUFFICIENT_SCOPES`/`UNAUTHORIZED` es `sin permiso`;
   `RATE_LIMITED`/`RATE_LIMIT` es `rate`. La UI traduce `deadline`/`error` a
   `sin dato`, pero el JSON conserva el estado exacto.
6. **Revisión y checks normalizados.** `reviewDecision` se reduce a `aprobado`,
   `cambios pedidos`, `revisión requerida` o `sin revisión`. Los checks se
   cuentan y se resumen en `ok`, `fail`, `pending`, `skip` o `none`; la UI los
   muestra como `ok`, `fallan`, `pendientes`, `salteados` o `sin checks`.
7. **Sólo `github.com`, sólo lectura.** El remoto se acepta en sus formas
   `git@github.com:owner/repo.git`, `https://github.com/...` o
   `ssh://git@github.com/...`; no hay Enterprise ni otros hosts. No hay tokens
   propios: se usa la sesión de `gh`. No se escribe, no se comenta, no se aprueba
   ni se mergea. La respuesta no lleva URL del remoto, rutas ni `stderr`.

## Alcance

- Un endpoint, un gate y una línea de UI; sin teclas nuevas, sin dependencias y
  sin escritura. El comando es `harpe serve --allow-github`.
- Hasta ocho proyectos por request; el resto se marca `truncated`. La caché es
  de 60 s y el `refresh` es explícito.
- La línea aparece en el árbol de proyectos y en la cabecera; el separador de la
  cabecera sólo se muestra cuando git y GitHub tienen algo que decir.
- Fuera de alcance: escribir o comentar PRs, aprobar/mergear, tokens propios,
  GitHub Enterprise, links del PR y notificaciones.

## Tests y verificación (Windows, 2026-12-11)

- `--lib` 403/403; `--lib serve` 128/128; `--test serve` 62/62; `--test browser`
  9/9; `--test home_ui` 44/44; `--test home_ops` 6/6; `--test serve_ws` 7/7;
  `verify-all` **159/159**. `fmt`, clippy `-D warnings` y `build --release` en 0.
- Prueba real del Tester: PR `Magamex/cuandonosjuntamos#1`,
  `checks.state=ok`, dos checks coincidiendo con `gh pr checks`; gate off con 0
  invocaciones; caché (1 invocación, `?refresh=1` → 2); timeout que mata el
  proceso; UI a 390 px sin scroll horizontal.

## Consecuencias

- El PR y sus checks quedan en la misma home que el diff y el routing, sin abrir
  otra pestaña.
- El gate hace visible la primera salida a internet: apagado por defecto, sin
  invocaciones y con `github: off` hasta que el operador lo habilita.
- El batch y la caché evitan una llamada por proyecto y por poll; el presupuesto
  mantiene la home respondiendo aunque `gh` se cuelgue.
- El vocabulario de estados permite que la UI sea honesta sin repetir mensajes
  crudos ni filtrar el remoto.
- La lectura no cambia el flujo de trabajo ni escribe archivos; sigue siendo un
  cockpit de observación.

## Límites

- **No hay PR, no hay línea.** Un proyecto sin PR abierto dice `sin PR`; sin
  repo, remoto, `gh`, sesión o permiso dice el estado correspondiente.
- **Sólo `github.com`.** Un remoto de GitLab, Bitbucket, Enterprise u otro host
  queda `sin remoto`; no hay descubrimiento alternativo.
- **La caché puede mentir por 60 s.** Un PR o un check recién cambiado puede
  aparecer con retraso hasta el próximo `refresh`.
- **El presupuesto puede dejar proyectos parciales.** Con ocho proyectos y `git`
  lento la medición dio 2,53 s (52 ms de más); con ocho `--project` el
  descubrimiento suma el cwd y marca `truncated`. Desde 0.29 la elegibilidad
  tiene 500 ms propios y 50 ms quedan de reserva; aun así, con ocho proyectos y
  `git` muy lento el primer request puede pagar el escaneo del ejecutable del
  wrapper (2,99 s medidos).
- **Un PR sin rollup se ve `sin checks`.** Desde 0.29 la línea queda `PR #n ·
  sin checks · revisión`; esta decisión describía el texto `checks sin checks`,
  que era la observación conocida de la pieza.
- **No hay links del PR ni notificaciones.** El título puede aparecer como
  tooltip, pero no se abre GitHub desde la línea ni se avisa de cambios.
- **Sin tokens propios.** Si `gh` no está instalado o no tiene sesión, no hay
  forma de leer el PR desde Harpe.
- **No se probó Enterprise ni otro host.** La compatibilidad declarada es sólo
  `github.com`.
