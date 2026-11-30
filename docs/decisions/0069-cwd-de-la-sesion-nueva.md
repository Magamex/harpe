# 0069 — Cwd de la sesión nueva

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `cac757a`

## Contexto

`0068` agregó el formulario para crear sesiones desde el picker, pero usaba el
cwd del daemon. Quien inicia el daemon desde un directorio y el mux desde otro
—o quien arranca el daemon una vez y trabaja en varios repos— veía al agente
nuevo en la carpeta equivocada. `harpe server new` tenía la misma limitación.
El daemon ya sabía spawnear con un cwd (`PtySession::spawn_with` y
`SessionManager::create_in`), así que faltaba exponerlo sin agregar un método.

## Decisión

1. **`cwd` opcional en `session.create`.** El campo es un string con la ruta;
   si falta o está vacío, el daemon conserva su directorio, así que los clientes
   viejos siguen funcionando. La ruta se pasa a `create_in`, que ya monta el
   PTY en ese directorio.
2. **La CLI puede elegirlo.** `harpe server new --cwd <ruta>` envía el campo.
   Una ruta relativa se resuelve contra el directorio del invocador antes de
   mandarla, no contra el cwd del daemon. Sin `--cwd` todo queda como antes.
3. **El mux usa su propio cwd.** Al arrancar, `run_mux` captura
   `std::env::current_dir()` y lo envía en cada `session.create`. El formulario
   dice `corre en el cwd de este mux · comillas dobles agrupan`. Si el cwd no
   se puede leer, omite el campo y cae al comportamiento anterior. Si la ruta
   no existe o no es un directorio, el spawn falla y el formulario queda abierto
   con el aviso, como cualquier otro error de `0068`.
4. **Sin método ni shell nuevos.** No cambia el nombre del método, no se
   interpreta la línea (sigue siendo argv) y no hay campo de cwd en el
   formulario: la decisión es del mux o de `--cwd`. Los paneles delegados
   conservan su worktree y no pasan por este campo.

## Alcance explícito

- No hay guardarraíl de rutas para `cwd`: es un cliente local y el daemon ya
  ejecuta comandos arbitrarios por diseño. La ruta inválida se rechaza al
  spawnear, no se normaliza en silencio.
- No se puede cambiar el cwd de una sesión ya creada; no hay `cd` remoto.
- `--cwd` no altera variables de entorno, usuario, worktree ni perfil.
- El formulario no muestra la ruta completa; el aviso y la documentación
  explican de dónde sale. `--plain` sigue permitiendo crear sesiones.

## Tests

- `server.rs` añade `test_session_create_honors_cwd`: crea una carpeta temporal
  con espacios, pide una sesión con `cwd`, adjunta y espera la salida de
  `cd`/`pwd` con esa ruta. También comprueba que `server new --help` expone
  `--cwd`.
- El helper `create_session` conserva su firma y delega en
  `create_session_in(..., None)`, así que los contratos existentes no cambian.
- `fmt --all -- --check`, `clippy --workspace --all-targets -- -D warnings`,
  `build --release` y `verify-all.ps1` en verde (`OK targets: 103`,
  `Failed targets: 0`).

## Verificación (Windows, 2026-11-30)

- PTY real con el daemon iniciado en `target/cwd-session-check/daemon-cwd` y el
  mux iniciado en `target/cwd-session-check/repo-mux`.
- `Prefijo+c`, `n`, `cmd.exe /c cd`, `Enter`: el panel nuevo mostró
  `D:\test\harpe\target\cwd-session-check\repo-mux`, no el directorio del
  daemon. `session.list` pasó de 1 a 2 sesiones y el formulario mostró el aviso
  `corre en el cwd de este mux`.
- `Prefijo+d` desadjuntó. El daemon privado, la terminal de verificación y el
  directorio aislado bajo `target/` quedaron cerrados y borrados.

## Consecuencias

- `client::new` recibe un `Option<&Path>` adicional; el CLI resuelve relativas y
  el mux manda absolutas. Cualquier otro llamador puede seguir pasando `None`.
- El protocolo gana un campo opcional, no un método: `session.create` sigue
  siendo compatible y `session.list` no cambia.
- La limitación de `0068` queda cerrada para el caso normal (mux y proyecto en
  el mismo directorio). Un agente lanzado con `--cwd` puede correr en otra
  carpeta a propósito; el daemon no lo impide.
- `0069` no reescribe `0068`: el formulario, el parser y la creación siguen
  igual; sólo cambia el directorio del hijo.
