# 0057 — CLI de atajos de solo lectura

Fecha: 2026-11-30
Estado: implementado; verificado y commiteado en `6951e36`

## Contexto

Las tres vistas ya tienen ayuda en pantalla: el mux con `Prefijo+?`, la barra
de agentes con `?` y el visor adjunto con `F1` (`0053`, `0054`). Esas tablas
están en dos módulos distintos y sólo se pueden ver abriendo un TUI, con una
sesión viva y una terminal con tamaño suficiente. Para consultar un atajo desde
un script, un issue o una revisión había que abrir una de las tres vistas o leer
el código fuente.

La pieza nueva es un comando de control que imprime las tres tablas como texto
plano, sin arrancar TUI ni daemon y sin escribir nada, moviendo primero las
tablas a `harpe-client::help` para que el overlay y el volcado no puedan
divergir.

## Decisión

1. **Una sola fuente de tablas.** `harpe-client::help` posee ahora
   `mux_help_lines`, `agents_help_lines`, `viewer_help_lines` y `keys_text`.
   `harpe-tui::help` reexporta esas funciones y conserva únicamente el estado
   modal y la decisión de teclas. El mux (`help_lines`) y la barra de agentes
   siguen leyendo exactamente el mismo texto que el comando nuevo.
2. **Comando de control.** `harpe keys [--view mux|agents|viewer|all]
   [--prefix TEXTO]` imprime las tablas pedidas. `viewer` admite el alias
   `visor`; el valor por defecto es `all` y el prefijo por defecto es `Ctrl+B`.
   No hay subcomandos, JSON, archivos ni opciones de escritura.
3. **Texto acotado.** Cada vista lleva un encabezado corto (`mux`, `agentes`,
   `visor`), las líneas son las mismas del overlay y el total se corta en 80
   líneas y 4000 caracteres, respetando fronteras de carácter. Hay un solo
   salto de línea final y ningún `\r`.
4. **Prefijo inerte.** El prefijo se aplana y se recorta con `fit_line` antes de
   entrar en la tabla. Un prefijo con saltos de línea no puede inyectar filas
   nuevas en el overlay ni en el volcado; uno muy largo no cambia el número de
   líneas.
5. **Sin filtrado de datos.** El comando no lee sesiones, notas, rutas, hashes,
   configuración global ni archivos del repo. Las tablas son constantes; el
   único dato externo es el prefijo que el propio usuario pasa por la línea de
   comandos.
6. **Sin piezas nuevas.** Sin daemon, protocolo, hooks, configuración global,
   escritura, dependencias ni llamada a modelo. No cambia el comportamiento de
   ninguna de las tres ayudas en pantalla.

## Interfaz

```text
harpe keys                          imprime mux, agentes y visor
harpe keys --view mux               sólo la tabla del mux
harpe keys --view agents            sólo la tabla de agentes
harpe keys --view visor             sólo la tabla del visor
harpe keys --view viewer            alias del anterior
harpe keys --view all --prefix ctrl-a   todas con otro prefijo
```

## Alcance explícito

- No hay `--json`: la salida es texto plano pensado para leerse o pegarse.
- No se persiste preferencia alguna; cada invocación recibe su prefijo.
- No se abre el visor ni se conecta al pipe del daemon.
- No se documentan aquí claves delegadas ni tokens: siguen sin cruzar a la
  ayuda.

## Tests

- `crates/harpe-client/tests/keys_text.rs`: 3 contratos — las tres tablas
  completas y acotadas; cada vista no filtra las otras; un prefijo con saltos
  no inyecta líneas y uno largo no crece la tabla.
- `crates/harpe-tui/tests/keys_cli.rs`: 3 contratos de binario — la salida por
  defecto contiene las tres tablas sin stderr; `--view` filtra, `--prefix` se
  refleja y `viewer` es alias de `visor`; un valor desconocido falla sin
  imprimir tablas.
- Los contratos previos de `help_overlay.rs`, `agents_help.rs` y
  `viewer_help.rs` siguen en verde tras mover las tablas.

## Verificación (Windows, 2026-11-30)

- Tests primero: los contratos fallaron antes de la implementación con
  `no KEYS_MAX_CHARS in help`, `no keys_text in help` y, en el binario,
  `--view` desconocido. Dos fallos intermedios ajustaron el recuento de líneas
  (el salto final no cuenta como línea) y la normalización de `\r\n` en el
  prefijo.
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
  -D warnings`, `target/verify-all.ps1` (`OK targets: 97`, `Failed targets: 0`)
  y `cargo build --release`: en verde.
- Volcado real con `harpe keys --view all --prefix ctrl-a`: tres secciones,
  `Prefijo ctrl-a`, `F4` y `Ctrl+Shift+Q` presentes; sin llaves JSON, ids ni
  rutas.
- Ejecución desde un directorio vacío bajo `target/`: `0` entradas después de
  `harpe keys --view visor`, sin pipe ni archivos creados.
- Sin terminal interactiva: no hay nada que verificar en PTY porque el comando
  no entra en raw mode ni adjunta sesiones.

## Consecuencias

- Añadir o cambiar un atajo obliga a cambiar una sola tabla: el overlay y
  `harpe keys` lo ven al mismo tiempo.
- La ayuda en pantalla recibe de paso un prefijo aplanado y acotado, así que
  un `--prefix` raro ya no puede romper la geometría del modal.
- La próxima pieza de búsqueda o copia no necesita otro formato de texto: puede
  reutilizar `keys_text` si necesita documentar sus teclas.
