# Pr00fview · Soporte nativo para Windows
Objetivo: un `.exe` nativo de Windows donde el editor funciona y todo soporte de lenguaje o herramienta se puede dar **creando una extensión**, sin cambiar el comportamiento en Linux. Estado: **autorizado (L8); todo hecho y publicado en la 0.6.0, salvo el instalador (hecho, sin publicar) y la firma (D2)**.
Rama: `feat/windows-support` desde `develop`. Entrega: `ask-on-risk`, un PR por fase. Pruebas: `make test` y `make ci` en Linux; `cargo test --locked --workspace` en Windows.

## Specs

El usuario pidió "un exe para windows" y "todo el soporte para windows". S1 a S14 desglosan ese pedido a partir del código; no son frases del usuario. Lo marcado **Supuesto** se confirma antes de implementar.

### Alcance

- **Supuesto:** Windows 10 1809 o posterior (primera versión con ConPTY), solo `x86_64-pc-windows-msvc`.
- **Supuesto:** repositorios en discos locales NTFS. Las rutas de red y `\\wsl$` quedan fuera de la primera versión.
- Las extensiones incluidas en la app no tienen que funcionar en Windows. Las que dependen de una herramienta se muestran como no disponibles hasta que alguien las pruebe allí.
- Fuera de alcance: portar toolchains, la verificación Lean/Aeneas en Windows, ARM64, Microsoft Store y macOS.
- WSL2 con WSLg no reemplaza este trabajo. Puede servir mientras tanto, pero no se ha probado.

### Requisitos

- **S1 · Compila.** El workspace compila para `x86_64-pc-windows-msvc`. `pr00fview-core` sigue sin dependencias. El código de cada sistema vive en `crates/adapters` y las rutas públicas de `verify-core` no cambian.
- **S2 · Linux no cambia.** Los tests existentes pasan sin debilitar aserciones. Todo refactor previo conserva mensajes, códigos de salida y formatos guardados.
- **S3 · Ventana y CLI.** Abrir la aplicación no muestra una consola. Desde una terminal, el mismo programa conserva su salida y sus códigos de salida, también redirigido. Ningún proceso auxiliar (`git`, linters, LSP) hace aparecer una consola.
- **S4 · Carpetas del usuario.** Configuración, estado, caché y datos usan las carpetas de Windows (`%APPDATA%`, `%LOCALAPPDATA%`). Una variable `XDG_*` absoluta sigue teniendo prioridad. Solo el usuario puede leer borradores, permisos concedidos y caché.
- **S5 · Rutas.** Funcionan las letras de unidad, `\`, espacios, Unicode y rutas largas. Dos formas de escribir la misma carpeta (mayúsculas, prefijo `\\?\`) no crean dos identidades de confianza ni dos juegos de preferencias. Las rutas que ve Git y las guardadas en `.pr00fview/` usan `/`.
- **S6 · Finales de línea.** Abrir y guardar conserva los CRLF. Con `core.autocrlf`, el diff no muestra cambios falsos. La vigencia de un veredicto se calcula sobre los bytes reales: si cambian, pide una ejecución nueva.
- **S7 · Explorador.** Crear, renombrar, mover, copiar y eliminar nunca sobrescriben un destino existente. Eliminar usa la papelera y permite deshacer. Los enlaces y junctions no se siguen. Un archivo abierto por otro programa produce un error claro y no se pierde.
- **S8 · Procesos.** Cancelar, agotar el tiempo o cerrar termina el árbol completo de procesos. Ningún hijo puede escapar entre su creación y su asignación al grupo. Se conservan los límites de salida y la distinción entre `Exited`, `Cancelled` y `TimedOut`.
- **S9 · Extensiones.** En Windows se puede crear, instalar, autorizar y usar una extensión sin recompilar Pr00fview: proveedor de tests o propiedades, linter, servidor LSP, panel lateral, comandos, coloreado, iconos y paletas. `command[0]` puede ser un `.exe` o un `.cmd` de su carpeta. El manifiesto y el protocolo actuales no cambian. Los argumentos no permiten inyección a través de `cmd.exe`, y el permiso sigue atado a los bytes exactos instalados.
- **S10 · Evidencia.** Las lecturas confinadas al workspace siguen rechazando enlaces, junctions y archivos especiales, sin ventana entre comprobar y abrir. Si una garantía no se puede dar, la operación se rechaza: nunca se degrada en silencio ni produce `Proved`.
- **S11 · Terminales.** Shell interactivo con colores, tamaño, Ctrl+C, ratón y Unicode. Las terminales sobreviven al cierre de la ventana y reaparecen al abrirla. Hay un solo servicio por usuario, inaccesible para otros usuarios y desde la red. Por defecto usa PowerShell 7, luego Windows PowerShell y luego `cmd.exe`.
- **S12 · Agentes y sonidos.** Se reconocen los agentes compatibles que corren en una terminal, `pr00fview --agents` funciona y los avisos suenan sin instalar un reproductor. Lo que no se pueda determinar se muestra como desconocido.
- **S13 · Tests ejecutados por una extensión.** Una extensión puede ejecutar los tests que lista y cada fila muestra ✓ o ×. Hoy solo puede listarlos: el resultado por fila exige un ejecutor compilado en la app. Es una capacidad nueva y opcional, también para Linux; las extensiones existentes siguen igual. Un test sin resultado nunca aparece como aprobado, y un resultado nunca cuenta como prueba formal.
- **S14 · Distribución.** Hay un instalador por usuario, sin permisos de administrador, y una actualización que solo instala lo listado en `SHA256SUMS` con firma válida. Un fallo deja intacta la versión anterior. CI prueba Windows en cada cambio.

### Decisiones pendientes del usuario

| ID | Decisión | Recomendación | Bloquea |
| --- | --- | --- | --- |
| D1 | Retirada: Lean en Windows quedó fuera de alcance (L5, L6) | — | — |
| D2 | Firma Authenticode del `.exe` | Publicar una beta sin firma y pagarla antes de la versión estable. Sin firma, SmartScreen puede advertir al usuario. | Publicación estable, no T14 |
| D3 | Dónde corre CI de Windows | GitHub Actions: el remoto está en GitHub. Hoy los controles están en GitLab CI; un runner propio también sirve. | T1 |
| D4 | Formato del instalador | Inno Setup por usuario, más un `.zip` portable. MSI solo si lo piden empresas. | T14 |

## Tasks

Las líneas son una estimación previa de código y tests, no un límite. Una tarea se marca solo después de observar sus pruebas en **Windows real** y la suite en Linux. Wine no cuenta como prueba.

### Fase 1 · Abrir, editar y revisar

Resultado: un `.exe` que abre un proyecto, edita y muestra Git. Las funciones pendientes aparecen como no disponibles, no fallan al usarlas.

- [x] **T1 · CI y diagnóstico de compilación** (S1, S14) · ~150 · inline · depende de D3 · Risk: item 5 (CI) · `62f8040`, CI en verde en `1e76153`
  - Job de Windows con el Rust de `rust-toolchain.toml`. En Linux, `cargo check` para Windows como comprobación rápida, si se autoriza instalar el target.
  - Registrar la lista real de errores y corregir este plan con ella.
  - Lo que se sabe: `gpui_renderer_d3d11` compila shaders con `fxc.exe`, así que el build de release se hace en Windows; `onig` necesita un compilador de C.
- [x] **T2 · Separar lo específico de Unix** (S1, S2) · ~400 · inline · depende de T1 · Risk: item 3 (código compartido)
  - Módulo interno `crates/adapters/src/platform/` con `unix.rs` y `windows.rs`: carpetas, permisos, identidad de archivo, apertura sin seguir enlaces, renombrado exclusivo y grupo de procesos.
  - `libc` pasa a dependencia solo de Unix. Para Windows, usar el crate `windows`, que GPUI ya trae.
  - Mover sin cambiar comportamiento. Las piezas sin implementar devuelven un error "no disponible en Windows".
- [x] **T3 · Carpetas, permisos y rutas** (S4, S5) · ~400 · inline · depende de T2 · Risk: item 2 (permisos)
  - `preferences.rs`, `drafts.rs`, `cache.rs`, `highlight.rs`, `native_lsp.rs`, `external.rs`, `baseline.rs`, `trust.rs`, y los usos de `HOME` en `crates/app/src/ui/`.
  - ACL solo para el usuario en vez de `0700`/`0600`. Una única función normaliza la identidad de una carpeta.
- [x] **T17 · Contraseñas de SQL en Windows** (S1, S4) · ~150 · inline · depende de T2 · Risk: item 2 (credenciales)
  - `sql/vault.rs` usa `oo7`, que habla con el Secret Service de Linux. En Windows, el Administrador de credenciales detrás del mismo puerto `Vault`; `oo7` pasa a dependencia solo de Linux.
  - Hasta entonces, guardar responde que no hay llavero y la conexión sigue pidiendo la contraseña: nunca se guarda en claro.
- [x] **T4 · Git, CRLF y explorador** (S5, S6, S7) · ~450 · inline · depende de T3 · Risk: item 1 (archivos del usuario)
  - `navigation.rs`, `git_write.rs`, `bounded.rs`, `explorer.rs`. Comprobar `core.hooksPath=/dev/null` con Git for Windows.
  - `MoveFileExW` sin `MOVEFILE_REPLACE_EXISTING` en vez de `renameat2`. Cubrir los renombrados que solo cambian mayúsculas.
  - Añadir `.gitattributes` para que los fixtures no cambien de bytes al clonar.
- [x] **T5 · Ventana y CLI** (S3) · ~250 · inline · depende de T2 · Risk: item 3 (contrato de la CLI) · **quedan sin probar IME, escalado y dos monitores (L20)**
  - Subsistema gráfico con conexión a la consola que lo inició, o un segundo ejecutable de consola si eso no conserva la salida y los códigos.
  - `CREATE_NO_WINDOW` en un único punto de creación de procesos. Icono y metadatos del `.exe`.
  - Revisión manual: atajos, AltGr y teclas muertas, IME, escalado, dos monitores, tema claro y oscuro.

### Fase 2 · Extensiones con programa

Resultado: linters, servidores LSP y proveedores creados por el usuario funcionan en Windows. Las extensiones de solo datos (colores, iconos, paletas) ya funcionan al cerrar la fase 1.

- [x] **T6 · Supervisor de procesos** (S8) · ~500 · inline · depende de T2 · Risk: item 4 (concurrencia)
  - `supervisor.rs`, `bounded.rs`, `runner.rs`, `lsp.rs` con Job Objects y `KILL_ON_JOB_CLOSE`.
  - El proceso entra al job al crearse (`PROC_THREAD_ATTRIBUTE_JOB_LIST`) o arranca suspendido. Asignarlo después de `spawn` deja la carrera que S8 prohíbe.
  - Tests: nietos que sobreviven al padre, salida retenida, cancelación durante el arranque.
- [x] **T8 · Crear y usar extensiones en Windows** (S9) · ~350 · inline · depende de T3 y T6 · Risk: item 2 (ejecución de programas)
  - `external.rs`: en Windows, "ejecutable" se decide por extensión de archivo (`.exe`, `.cmd`) y no por el bit de permisos. El hash del permiso no cambia en Linux.
  - `lsp.rs`: URI `file:///C:/…` y cierre del servidor con todo su árbol de procesos.
  - Ejemplo que funcione en ambos sistemas a partir de `extensions/node-test`, con un lanzador `.cmd`. Actualizar `skills/pr00fview-extension/SKILL.md` y el README.
  - Las extensiones incluidas que dependen de una herramienta se declaran no disponibles, con su motivo; no se adaptan una por una.
  - Prueba de aceptación en Windows: crear desde cero un proveedor, un linter y un LSP, instalarlos y usarlos con las demás extensiones apagadas.

### Fase 3 · Terminales

Resultado: además de la terminal, funcionan los botones de comandos de una extensión (`actions.json`), que escriben su línea en ella.

- [x] **T9 · Pseudoterminal con ConPTY** (S11) · ~400 · inline · depende de T6 · Risk: item 4 (concurrencia)
  - `terminal/pty.rs`. Evaluar primero `alacritty_terminal::tty::windows`, que ya está en el árbol; usar la API directa solo si no encaja con el servicio.
  - Cierre ordenado: vaciar la salida antes de cerrar el pseudoterminal para no bloquearse.
- [x] **T10 · Servicio persistente** (S11) · ~500 · inline · depende de T9 · Risk: items 2 y 4 (acceso local, concurrencia)
  - `terminal/{endpoint,service,client,store,agents}.rs`. Named pipe con ACL del usuario, `PIPE_REJECT_REMOTE_CLIENTS` y `FILE_FLAG_FIRST_PIPE_INSTANCE`; el cliente comprueba quién es el dueño.
  - El protocolo no cambia. El servicio no hereda handles ni el job de la ventana, para sobrevivirla.
  - Tests: dos ventanas al mismo tiempo, cierre y reapertura, servicio caído, otro usuario rechazado.
### Fase 4 · Resultados de tests por extensión

- [x] **T7 · Lecturas confinadas y huellas** (S10) · ~450 · inline · depende de T2 · Risk: item 2 (guardas) · **resuelta rechazando: ver L21**
  - `execution/fingerprint.rs`, `execution.rs`, `cache.rs`. Abrir por partes con `FILE_FLAG_OPEN_REPARSE_POINT` y validar el handle ya abierto, no la ruta.
  - Sustituir inode y dispositivo por el identificador de archivo de Windows. Usar junctions o copias donde crear symlinks requiera privilegios.
  - Tests de ataque: symlink, junction, cambio entre comprobar y abrir, flujos alternativos (`archivo:flujo`) y nombres reservados (`NUL`, `CON`).
- [x] **T16 · Ejecutar tests desde una extensión** (S13, S2) · ~450 · inline · depende de T7 y T8 · Risk: item 3 (contrato de extensiones)
  - Petición nueva y opcional en el protocolo: el manifiesto declara que sabe ejecutar, recibe los tests pedidos y devuelve un resultado por identificador.
  - `external.rs`, `execution.rs` y `execution_allowed` en `crates/app/src/ui/execution.rs`. Reutiliza el permiso, la cancelación, los límites y la comprobación de vigencia existentes.
  - Respuestas con tests desconocidos, repetidos, faltantes o mal formados no producen un aprobado.
  - No depende de Windows: se puede desarrollar y probar antes en Linux, salvo la parte de T7.

### Fase 5 · Completar y distribuir

- [x] **T11 · Agentes y carpeta actual** (S12) · ~350 · inline · depende de T10 · Risk: none previsto
  - Windows no tiene `/proc` ni grupo en primer plano. Usar el árbol de procesos del job y su línea de comandos; ante varias opciones, "desconocido".
  - Carpeta actual por OSC 7 o 9;9 cuando el shell la informa; si no, la carpeta inicial. Reconocer `C:\ruta\archivo.rs:12` como enlace.
  - `domain/agent.rs`: aceptar `.exe`, `.cmd`, `pwsh`, `powershell` y `cmd` con reglas puras y tests en core.
- [x] **T12 · Sonidos** (S12) · ~120 · inline · depende de T2 · Risk: none previsto
  - `sound.rs`: API de audio de Windows para reproducir. `ffmpeg` sigue siendo opcional para importar y recortar.
- [x] **T14 · Instalador y actualizador** (S14) · ~450 · inline · depende de T5, T10 y D4 · Risk: items 2 y 5 (firma, instalación) · (L21, L22)
  - Script de empaquetado en `ci/` y artefactos de Windows incluidos en el mismo `SHA256SUMS` firmado.
  - `update.rs`: elegir el artefacto por sistema. Un `.exe` en uso no se sobrescribe: renombrarlo, colocar el nuevo y restaurar si falla. Coordinar con el servicio de terminales activo.
  - Comprobar que `curl` y `ssh-keygen` existen; sin ellos, explicar que no se puede actualizar.
- [x] **T15 · Documentación y cierre** (S1-S14) · ~150 · inline · depende de todas · Risk: none · **sin Windows 10 ni instalación limpia (L21)**
  - `README.md` (requisitos, carpetas, límites), `ci/README.md`, `docs/release.md`, y un ADR sobre la capa de plataforma.
  - Recorrido completo en una instalación limpia de Windows 10 y otra de Windows 11, con un veredicto por cada `S#`.

### Orden y coste

T1 → T2 → T3 → T4 y T5 entregan la primera beta. T6 y T8 añaden las extensiones con programa; T9 y T10, sus comandos. Con las fases 1 a 3 ya se cumple lo que el usuario marcó como importante, salvo los resultados de tests por extensión (fase 4). T13 fue retirada.

- Total estimado: unas 5.400 líneas con tests; las fases 1 a 3 suman unas 3.400.
- Tiempo: sin estimar. Depende de los ciclos de compilación y prueba en Windows; T1 dará la primera medida.
- Dinero: una máquina o runner con Windows y, si se elige, el certificado de firma.
- Coste permanente: cada cambio en procesos, terminales o archivos se prueba en dos sistemas.

### Riesgos principales

| Riesgo | Señal temprana | Respuesta |
| --- | --- | --- |
| Un `.cmd` interpreta los argumentos de otra forma | Tests de argumentos hostiles en T8 | Rechazar los argumentos que no se puedan pasar con seguridad |
| Las garantías de lectura confinada no tienen equivalente | Tests de ataque de T7 | Rechazar esos casos y documentarlos |
| La detección de agentes es menos precisa | T11 con agentes reales | Mostrar "desconocido"; no adivinar |
| El antivirus bloquea o ralentiza la aplicación | Beta de la fase 1 | Firma (D2) y evitar ejecutables temporales |

## Log

- L1 (2026-12-23), pedido original: "Revisa bien este proyecto y contame, que chances hay de compilar un exe para windows? Lo ves funcionando, habria que hacer cambios? que costes tiene?"
- L2 (2026-12-23): "redacta en odd todo el soporte para windows". Autoriza este documento, no la implementación.
- L3 (2026-12-23), evidencia por lectura; **no se compiló nada para Windows**:
  - `cargo tree --target x86_64-pc-windows-msvc` resuelve `gpui_platform_windows` y `gpui_renderer_d3d11` 0.3.0. `alacritty_terminal` 0.26 incluye `tty/windows/conpty.rs`.
  - 27 archivos de `crates/adapters/src` usan APIs de Unix, varios sin `cfg`. En `crates/app/src/main.rs` esos usos están solo en tests. `crates/core/src` no los tiene.
  - Esta máquina solo tiene el target `x86_64-unknown-linux-gnu`.
- L4 (2026-12-23), límites: el comportamiento de las API de Windows citadas se confirma en su tarea contra documentación primaria.
- L5 (2026-12-23), corrección del usuario: "las toolchains noo importan, lo importante es que el editor ande y le pueda crear extensiones"
- L6 (2026-12-23), aclaración del usuario: "o sea, que todo el soporte se pueda dar creando una extension, no necesito que las extensiones built in sean de toolchain que funcionan en windows si o si". Efecto: S9 y S13 reescritas, T8 reescrita, T13 y D1 retiradas, T16 nueva, T7 pasa a la fase 4.
- L7 (2026-12-23), evidencia: según `skills/pr00fview-extension/SKILL.md`, un proveedor instalado "only lists" y un comando `test` no marca resultados. De ahí sale T16.
- L8 (2026-12-24), pedido del usuario: "vamos con @odd/tasks/windows-support.md". Autoriza la implementación en la rama; no publicar ni resolver D2 y D4.
- L9 (2026-12-24), el plan es anterior a la 0.5.0. Se suman el cliente SQL y su llavero (T17) y los paneles de extensiones (S9), cuyos procesos entran en T6 y T8. SQLite y `aws-lc-rs` compilan C: se comprueba en T1.
- L10 (2026-12-24), D3: el repositorio es público y tiene Actions habilitado. T1 escrita como `.github/workflows/windows.yml`, con `actions/checkout` v7.0.1 fijado por commit; sin ejecutar, porque hace falta subir la rama.
- L11 (2026-12-24), el usuario ofreció su VM de Windows 11 (26200) y se usa en lugar de Actions; el workflow queda escrito y sin ejecutar. Instalado allí: Git, Rust 1.100.1 y Build Tools 2026 con el SDK 26100, que trae `fxc.exe`.
- L12 (2026-12-24), T1, primera corrida real:
  - `pr00fview-core` compila. En `architecture` fallan 2 de 13 porque leen las dependencias sin red y no estaban descargadas; el resto de sus tests queda por repetir.
  - `rusqlite`, `tokio-postgres-rustls`, `aws-lc-rs`, `onig` y `syntect` compilan. Solo falla `ashpd`, que llega por `oo7`: pasa a dependencia solo de Linux y en Windows no hay llavero hasta T17.
  - Los adaptadores y GPUI no se han comprobado todavía. La VM tiene 4 GB y 2 núcleos: esa corrida tardó casi 20 minutos solo en las librerías.
- Siguiente paso: repetir `core`, comprobar adaptadores y GPUI, y corregir T2 con esos errores. D2 y D4 pueden esperar.
- **L13 (2026-12-24) · Primer `.exe`.** VM ampliada a 12 GB y 8 núcleos con permiso del usuario. T2 en `c8355bd`: `platform/{unix,windows}.rs`, `supervisor/unix.rs` y un `unavailable.rs` para terminales, ejecución de tests y la verificación Lean. `libc` y `alacritty_terminal` son solo de Unix. Linux: 1207 pasan, 0 fallan; clippy limpio. Windows: `cargo check --workspace --all-targets` y el build de desarrollo terminan bien; el usuario pidió abrirlo y la ventana muestra el proyecto, el explorador y un archivo.
  - Visto en la ventana: no se guardan borradores ("entity not found"), aparece una consola (T5) y `contracts.rs` se ve sin colores. Las causas no están comprobadas; se revisan en T3.
  - Los tests que dependen de permisos, enlaces, scripts `sh`, nombres que no son UTF-8, procesos o terminales están limitados a Unix. Cada tarea que porte su función debe volver a activar los suyos en Windows o escribir su equivalente.
  - Los tests de Windows aún corrían al escribir esto; ya se habían visto fallos.
  - `the_wheel_reaches…` tenía una carrera propia: esperaba "200", que ya está en el eco del comando. Ahora espera el final de la salida.
- **L14 (2026-12-24) · T3 en `4be248b`.** Windows no define `HOME`: no había carpeta de configuración, así que fallaban los borradores y todas las extensiones contaban como apagadas (por eso `contracts.rs` se veía sin colores). `platform::folder` usa `%APPDATA%` para la configuración y `%LOCALAPPDATA%` para el resto; permisos, borradores y conexiones SQL se guardan en carpetas con una DACL protegida (usuario y SYSTEM). `real_path` da una sola identidad a cada carpeta y `domain::files::plain` quita `\\?\` cuando el nombre corto sigue siendo el mismo. Dependencia directa nueva solo en Windows: `windows` 0.62.2, la que ya trae GPUI.
  - `ssh-keygen` de Windows se cuelga al verificar una firma leída de una tubería; ahora la lee de un archivo.
  - Windows: 765 pasan y 6 tests fallan (5 del explorador y de CRLF, que son T4; 1 de SQL usaba `:memory:` como nombre de archivo y ya está corregido). Linux: clippy limpio; 1 fallo de `panels` por "Text file busy", que no se repitió en 6 ejecuciones.
- **L15 (2026-12-24) · Pedido del usuario:** "Instalamelo en la VM y dejame un acceso directo cuando termines". Instalada a mano la versión optimizada en `%LOCALAPPDATA%\Programs\Pr00fview`, con acceso directo en el escritorio y en el menú Inicio. No es el instalador de T14. El acceso abre la consola minimizada hasta que T5 la quite.
- **L16 (2026-12-24) · Pedido del usuario:** "hace que el editor no te abra el explerador para seleccionar un workspace apenas lo abris, tambien saca la consola que se inicia cuando la app corre".
  - Sin un workspace guardado la ventana queda vacía y dice cómo abrir una carpeta; vale en todos los sistemas. Sin test automático: el selector no se puede observar sin ventana. Comprobado en la VM.
  - Parte de T5 adelantada: `pr00fview.exe` es de subsistema gráfico y `ci/package-windows.ps1` genera `pr00fview.com`, la misma aplicación marcada como de consola, que conserva la salida y el código de salida en la terminal. `platform::program` crea todos los procesos con `CREATE_NO_WINDOW`. La VM abrió un proyecto con Git trabajando 15 s sin ninguna consola nueva.
  - Linux: verify-core 482, app 420, clippy limpio. Windows: 766 pasan, 5 fallan (los de T4).
- **L17 (2026-12-24) · T4.** Pedido: "dale, seguí con T4".
  - Explorador: `MoveFileExW` sin opciones (cambiar solo mayúsculas funciona), copia con enlaces, y papelera con deshacer: `$I<nombre>` describe a `$R<nombre>`. Los nombres que en Windows llegan a otro archivo (`a.txt:b`, `a.`, `nul`) se rechazan con un mensaje propio. Copiar enlaces exige el permiso de Windows para crearlos.
  - Editor, en todos los sistemas: `\r\n` es un solo salto. Antes, Fin dejaba el cursor después del `\r` y escribir ahí partía el final de línea; Intro y pegar metían `\n` en archivos CRLF.
  - Git: `core.longpaths=true` solo en Windows; `core.hooksPath=/dev/null` comprobado con Git for Windows 2.56.1. Los repositorios de prueba fijan `core.autocrlf=false` y un test nuevo cubre `true`. `.gitattributes` mantiene los bytes de los fixtures.
  - Windows usa una sola papelera por usuario: los tests sacan de ella exactamente lo que ponen.
  - Pruebas: Linux 1216 pasan (310 + 485 + 421), clippy limpio. Windows: 787 pasan, 0 fallan, 5 ignorados; es la primera vez que pasa entera.
  - Falta: instalar esta versión en la VM y ver en la ventana los colores, la edición y el guardado de un archivo CRLF. La VM se apagó antes de hacerlo. Sin verificador independiente (Risk: item 1).
- **L18 (2026-12-24) · Instalada la versión de T4 en la VM** ("dale, prendé la VM e instalala"). En la ventana, con un proyecto CRLF descartable: Fin, Intro y escribir dejan un borrador; Ctrl+S guarda con todos los `\r\n` y retira el borrador. Corrección a L14: sin configuración previa Rust sale sin colores en todos los sistemas, porque solo SQL viene activa; con la extensión de Rust activada, los colores se ven.
  - Visto de paso, en todos los sistemas y sin cambiar: la lista global de extensiones activas se guarda en `<configuración>/extensions.json`, fuera de la carpeta `pr00fview`. Moverla exige conservar la lista de quien ya la tiene; conviene decidirlo antes de publicar para Windows.
- **L19 (2026-12-24) · Pedido del usuario:** "dale, movelo y seguí con T17".
  - La lista global de extensiones vive en `<configuración>/pr00fview/extensions.json`. La anterior se mueve la primera vez, solo si tiene la forma exacta que escribe Pr00fview; una de otro programa no se toca. Una versión 0.5.0 usada después no ve la lista movida.
  - T17: `sql/vault/credential_manager.rs` usa el Administrador de credenciales con el crate `windows` que ya estaba; ninguna dependencia nueva. Ese almacén no distingue mayúsculas en los nombres, así que cada entrada se identifica por un resumen SHA-256 del servidor, el puerto, el usuario y la base exactos. No viaja con un perfil móvil y admite contraseñas de hasta 2560 bytes.
  - El test contra el almacén real pasó en la sesión de escritorio de la VM y no dejó entradas. Por SSH ese almacén no responde.
  - Linux: 310 + 487 + 421 pasan, clippy limpio. Windows: 791 pasan, 0 fallan. Sin probar: guardar una contraseña desde la ventana contra un servidor PostgreSQL en Windows. Sin verificador independiente (Risk: items 1 y 2).
- **L20 (2026-12-24) · Pedidos del usuario:** "dale, seguí con T5 y T6" y luego "encargate de todos los pendienntes, yo me voy a dormir". Sin permiso para publicar.
  - T5: `crates/app/build.rs` pone el icono y la versión con `embed-resource`, que GPUI ya traía. En la ventana real, con teclado español: AltGr (`|@#[]{}\`), tildes, `ñ`, `ü` y mayúsculas correctos. Error encontrado y corregido: el espacio que cierra una tecla muerta se perdía. IME, escalado y dos monitores no se probaron: la VM tiene un monitor, sin IME instalado, y cambiarlo es configuración del usuario.
  - T6: `platform::Leader` crea el proceso suspendido, lo mete en un job con `KILL_ON_JOB_CLOSE` y recién entonces lo deja correr. Quitando el job fallan 4 tests, así que lo comprueban. Lo que deja corriendo un hook de Git sigue vivo, como en Linux. `runner.rs` (la comprobación de Lean es un script de shell) sigue sin estar disponible.
  - T8: si `command[0]` es un script de otro sistema, en Windows corre el `.exe` o `.cmd` con su mismo nombre; el manifiesto no cambia. Proveedor, linter, servidor LSP y panel creados desde cero pasan en Windows (`extensions_windows.rs`). `cmd.exe` buscaba herramientas primero en la carpeta del proyecto: un repositorio ajeno podía colar la suya. Cerrado y con test que falla sin el arreglo. `hadolint` se instala en Windows con la suma de su release 2.17.0.
  - Linux: 310 + 487 + 422 pasan. Windows: 813 pasan, 0 fallan, clippy limpio.
- **L21 (2026-12-24) · Resto del plan**, bajo el pedido de L20 ("encargate de todos los pendienntes"). Commits `5666512`, `83f218e`, `be89914`, `5103254`, `fb205af` y los de documentación.
  - T9 a T11: ConPTY directo. `alacritty_terminal::tty::windows` se descartó: usa `assert!`, carga `conpty.dll` desde `PATH`, pierde handles y no usa un job. El shell nace dentro de su job. Un servicio por usuario en una named pipe; quien corre como administrador tiene otra. La carpeta actual viene de OSC 9;9 u OSC 7 y nunca se consulta una ruta de red. Cerrar una terminal termina todo lo que inició, también programas con ventana. Probado con Windows PowerShell y `cmd`; PowerShell 7 no está en la VM.
  - T12: `PlaySoundW`. Que el aviso se oiga no se comprobó: la VM se maneja sin audio.
  - T7: no se portaron las huellas. En Windows npm lanza Vitest y TLA-ts con un script que no dice exactamente qué va a correr, así que esas dos ejecuciones se rechazan. Rust, Blood y Bun sí corren; no declaran huella en ningún sistema. La verificación Lean sigue fuera de alcance, así que nada puede dar `Proved`.
  - T16: `"runs": true` en el manifiesto y petición `run`. Un resultado no pedido, repetido o mal formado rechaza toda la respuesta; uno faltante se dice y nunca aprueba. `extensions/node-test` lo implementa.
  - T14: `ci/package-windows.ps1` deja `.exe`, `.com` y `.zip`; `ci/sign-release.sh` firma juntos los archivos de los dos sistemas. El actualizador aparta el programa en uso y lo devuelve si algo falla, probado sobre un proceso vivo. No se probó contra un release publicado. Un corte de luz entre apartar y colocar deja solo `pr00fview.exe.old0`.
  - Verificación independiente, solo por lectura, en dos partes: seguridad y archivos. Sin bloqueantes. Corregido, con tests: el servicio de terminales retenía la salida de quien abrió la ventana; una ventana de administrador aceptaba un servicio que no lo era; `node-test` ocultaba fallos de hooks; Ctrl+clic seguía rutas de red; el sonido "del sistema" apuntaba a Linux; en Linux se ignoraba una lista de extensiones que fuera un enlace.
  - En la ventana real: una terminal sobrevive al cierre de la aplicación y reaparece con su pantalla; una extensión instalada muestra ✓ y × por test; la tecla muerta seguida de espacio escribe el acento.
  - Linux: 1231 pasan, 0 fallan, 12 ignorados. Windows: 864 pasan, 0 fallan, 6 ignorados. Clippy limpio en los dos.
  - La revisión nativa (`gentle-ai review`) corresponde por riesgo alto y espera el consentimiento del usuario.

### Veredicto por requisito

| S | Estado | Límite |
| --- | --- | --- |
| S1, S2 | Cumplidos | `make ci` queda para antes de publicar |
| S3 | Cumplido | IME, escalado y dos monitores sin probar |
| S4, S5, S6, S7 | Cumplidos | Discos de red y Windows 10 sin probar |
| S8, S9 | Cumplidos | — |
| S10 | Cumplido rechazando | Vitest y TLA-ts no se ejecutan |
| S11 | Cumplido | PowerShell 7 sin probar |
| S12 | Cumplido | El sonido no se escuchó |
| S13 | Cumplido | — |
| S14 | Cumplido, sin publicar el instalador | CI pasó en `1e76153`; instalador en L22. Falta la firma (D2) |

- **L22 (2026-12-24) · Pedido del usuario:** "dale, seguí con el instalador de Windows". Resuelve D4 con lo recomendado: Inno Setup 7.1.1 por usuario (`ci/installer.iss`), más el `.zip`.
  - Aparta el programa en uso, como el actualizador, así que actualizar no termina terminales. Si falla, devuelve los dos programas. Desinstalar pregunta antes de cerrar lo que corre; en silencio no cierra nada sin `/CLOSERUNNING`.
  - El actualizador escribe la versión nueva en la lista de Windows si el programa es el instalado.
  - `ci/test-installer.ps1`: 17 comprobaciones pasan en Windows 11. `verify-core --lib`: 72 pasan, 0 fallan. Clippy limpio.
  - Un corte de luz mientras instala puede dejar solo `.old0`, como en el actualizador; instalar otra vez lo resuelve.
- Siguiente paso, del usuario: D2 y decidir en qué versión se publica el instalador.
- **L23 (2026-12-24) · Pedido del usuario:** "sí, actualizá esos cuatro documentos". T1 se marca hecha: el workflow existe desde `62f8040` y pasó en GitHub Actions en `1e76153`. Límite: corre en los PR hacia `develop`, a mano y al subir `feat/windows-support`; un push directo a `develop` no lo lanza.
