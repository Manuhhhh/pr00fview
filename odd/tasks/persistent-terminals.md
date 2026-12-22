# Proofview · Terminales persistentes y agentes
Plan de producto y ejecución. La lista de terminales pertenece al usuario en esta
máquina y está disponible desde cualquier proyecto. Abrir otra carpeta cambia
el código que se revisa y el directorio inicial de la próxima terminal. Cada
terminal existente conserva su directorio y sus procesos.
Rama `feat/persistent-terminals` (sobre `feat/workflow-extensions`). Entrega:
`ask-on-risk`. Pruebas: `./flint test --locked`, cierre con `make ci`.

## Specs
Texto citado literalmente de esta propuesta, que el usuario confirma como expresión de lo que quiere implementar (ver L1).
- S1: "La lista de terminales pertenece al usuario en esta máquina y está disponible desde cualquier proyecto."
- S2: "Cada terminal existente conserva su directorio y sus procesos."
- S3: "**Una terminal visible por vez.** Cada fila representa una ventana de trabajo independiente dentro de Proofview."
- S4: "**Volver al código** restaura el documento, borrador, deshacer, cursor, desplazamiento y disposición anterior" y "Alternar vistas nunca guarda, descarta ni ejecuta una verificación."
- S5: "La salida de una terminal jamás actualiza por sí sola un veredicto de revisión."
- S6: Tabla «Qué sobrevive», al cerrar Proofview: "Desconectar la interfaz. El servicio local conserva las sesiones." Al reiniciar la máquina: "Nunca repetir el comando del usuario".
- S7: "Evitar guardar entradas, argumentos completos, variables de entorno o transcripciones en las preferencias o registros de Proofview."
- S8: "Objetivo inicial con cinco perfiles" de agentes: Codex, Claude Code, OpenCode, Antigravity CLI y Pi; "Nunca responder ni aprobar acciones automáticamente."
- S9: "Si falta el servicio, mantener usable el editor y explicar el error."
- S10: "Quiero que se pueda ver el diff a la derecha de la terminal, como la imagen que te pasé." Reemplaza el ancho completo de S3. La imagen muestra resumen con archivos y líneas sumadas y quitadas, y debajo cada archivo con líneas numeradas, marcadas y coloreadas. Supuesto: el diff es el de la carpeta de la terminal. Sus botones `ask`, `source` y `/diff` no se copian.
- S11: "Quiero que la pantalla este repartida mas o menos con esta proporcion, [Image #2]. que lo mas grande sea la terminal, tambien quiero que se puedan tener varias ventanas en una terminal. Que se puedan abrir y cerrar en la parte de arriba del recuadro de la terminal, similar a como se manejan en un navegador". La imagen reparte el área junto a la barra en 70% terminal y 30% diff. Supuestos: cada pestaña es un proceso propio en la carpeta de la sesión, y la última no se cierra desde la pestaña (finalizar la terminal es otra acción, con confirmación).
- S12 (reemplazada por S14): "Exigí hc instalado y seguí con la terminal real". Proofview no incluye ni instala `hc`; sin él explica el error y el editor sigue usable.
- S13: "QUiero que una terminal se pueda cerrar, y que la ultima pestaña tambien tenga x, que te pregunte si queres cerrar la terminal cuando es la ultima, aceptar cancelar o no mostrar de nuevo (se cerrarian siempre al cerrar todas las ventanas)". Reemplaza el supuesto de S11 sobre la última pestaña. Supuesto: «no mostrar de nuevo» cierra ya y desde entonces cierra sin preguntar.
- S14: a "No se puede hacer algo dentro del programa para las terminales?" se ofreció "a service of our own: the same Proofview binary running in the background, nothing to install, terminals survive closing Proofview" y el usuario respondió "Sí, pasemos al servicio propio".
- S15: "Esto viene bien pero le hace falta mucha legibilidad y coloreado de texto" , "En este ejemplo se permite scrollear la lista de archivos alterados y los diffs son otro scroll aparte" y "como esta el \"x more below\" tambien quiero un indicador para arriba".
- S16: "EL logo de claude se ve bug, es como si hubiera una separacion de un pixel entre los caracteres, y creo que la terminal tiene algun problema de rendimiento, la noto medio lenta".
- S17: "Perdon me exprese mal, quise decir que el + para abrir una terminal y el de la ventana, tiene que ser mas grande porque no es legible".
- S18: "Ahh, entonces hacde falta algun indicador claro que te haga saber que el diff es de otro directorio". El diff sigue siendo el de la carpeta de la terminal; se avisa cuando no está dentro del proyecto abierto.
- S19: "que la misma proporcion diff terminal se aplique par codigo y recuadro de tests y teoremas, tambien quiero una barra de scroll para ambos, asi puedo arrastrar y scrollear mas rapido si el scroll es demasiado amplio, tambien dale un min height considerable a la barra de scroll, para que no sea dificil de clickear". Reparto por defecto 70/30 (una sola constante). Supuesto del orquestador: "ambos" se lee amplio (editor, panel de tests/teoremas, diff y su lista, historial del terminal; oculta en pantalla alternativa).
- S20: "quiero poder hacer click derecho a los archivos del diff y poder clickear un open file u open diff para el git diff". Actúan sobre la carpeta del diff, sin cambiar de proyecto; fuera del proyecto abierto el archivo se muestra en solo lectura; un borrado no se abre.
- S21: "El header no debe desaparecer cuando entras a las terminales". En la vista de terminal, los controles de revisión (Verify, aceptar, deshacer, borrar) se ven deshabilitados; las vistas Rust/Ambos/Lean vuelven al código. El pie también se mantiene ("CLAUDIO, el footer me desaparece cuando abro una terminal, eso no deberia ocurrir"); sus flechas vuelven al código antes de seleccionar.

## Tasks
Detalle y criterios de cierre en la sección de entregas. Ruta: parent inline salvo disparador de writer.
- [x] T0 (S1, S6, S8): prototipo descartable del motor y del servicio. Route: inline, entorno de prueba propio. Evidencia: L3-L5.
- [x] T1 (S1-S4, S9): barra y navegación con sesiones simuladas. Route: inline. Evidencia: L6.
- [x] T1b (S10): diff a la derecha de la terminal. Route: inline. Evidencia: L7.
- [x] T1c (S11): proporción y pestañas por terminal. Route: inline. Evidencia: L9.
- [x] T2 (S2, S5-S7, S9, S13-S21): terminal interactiva y persistencia. Route: delegada (contexto del principal). Commit: pending. Alto riesgo (ítem 4, concurrencia y procesos): commit propio.
- [x] T3 (S8): cinco perfiles de agentes. Route: pending. Commit: pending.

## Diseño

## Interacción

Usar el espacio inferior de la barra lateral izquierda señalado en la captura.
El árbol de archivos queda arriba. El separador horizontal permite ajustar la
altura. El encabezado y el filtro quedan fijos al desplazar la lista.

```text
 Explorador                  │  Revisar API    ~/api           Volver al código
   src/                      │
     counter.ts              │  $ codex
   counter.test.ts           │  …
   counter.tla.ts            │
 ─────────────────────────── │
 ⌄ Terminales  4          +  │
   Buscar por nombre…        │
 ▌ Revisar API       Codex   │
   api · Espera respuesta    │
   Pruebas           Claude  │
   web · Trabajando          │
   Servidor          Shell   │
   web                       │
   Migración         Pi      │
   tools · Sin estado        │
```

- **+** crea una sesión interactiva en la raíz del proyecto abierto o en la
  carpeta personal si no hay proyecto. Asignar un nombre editable como
  «api · 2», quitar un filtro que la oculte, seleccionarla y darle el foco.
  Cada pulsación intencional abre otra sesión. Seleccionar una existente
  vuelve a conectarla sin lanzar otra shell.
- **Una terminal visible por vez.** Cada fila representa una ventana de trabajo
  independiente dentro de Proofview. Al elegirla, ocultar editor y panel de
  revisión. A la derecha de la barra lateral van la terminal y, junto a ella, los
  cambios Git de su carpeta, con el ancho ajustable y la opción de ocultarlos.
  Mostrar su nombre y carpeta real para evitar confundirla con el proyecto abierto.
- **Volver al código** restaura el documento, borrador, deshacer, cursor,
  desplazamiento y disposición anterior, incluidas la pestaña, búsqueda y
  anchura del [panel de revisión](workflow-extensions.md). Abrir otro archivo
  también vuelve al código y conserva el aviso actual por cambios sin guardar.
  Alternar vistas nunca guarda, descarta ni ejecuta una verificación.
- **Lista global.** Permitir renombrar, filtrar por fragmentos del nombre sin
  distinguir mayúsculas y elegir con flechas y Enter. El filtro no desconecta
  una terminal activa. Usar desplazamiento independiente para archivos, sesiones
  e historial de la terminal. Mantener el orden aunque cambien los estados.
  Conservar el bloque al alternar Explorador, [Git](git-review.md) y Buscar.
  Al volver desde la terminal al diff, restaurar archivo, bloque y borrador.
  En ventanas estrechas
  reutilizar la barra superpuesta y dejar accesible el selector.
- **Teclado.** Con el foco en la terminal, enviar entradas al proceso, incluidos
  Ctrl+C, Escape, Tab, flechas y los atajos de revisión. Con el foco en el
  filtro, escribir solo ahí. Incluir selección, copiar, pegar, desplazamiento,
  colores, Unicode, redimensionado y pantalla alternativa para aplicaciones
  interactivas. Al volver al editor restaurar el foco anterior.
- **Cambios externos.** Si un agente modificó el archivo, al volver comprobar
  el disco y la vigencia de la evidencia. Preservar cualquier borrador y avisar
  de conflictos. Mantener la comparación antes de guardar. La salida de una
  terminal jamás actualiza por sí sola un veredicto de revisión.

## Qué sobrevive

| Evento | Comportamiento esperado |
| --- | --- |
| Cambiar de terminal o volver al código | Sigue corriendo en segundo plano. Al volver se ve la pantalla actual y el historial disponible |
| Abrir otro proyecto | Mantener toda la lista, los nombres y la conexión de la terminal seleccionada. No enviar `cd` |
| Cerrar Proofview o perder la ventana | Desconectar la interfaz. El servicio local conserva las sesiones |
| Reabrir con otro proyecto o sin carpeta | Mostrar de inmediato la lista global y reconciliarla con el servicio. Si se cerró viendo una terminal viva, volver a ella |
| Perder la conexión con el servicio | Mostrar «Reconectando», suspender escritura, descartar entradas pendientes y recuperar la lista. Evitar sesiones duplicadas |
| Terminar el agente y volver a la shell | Quitar la marca del agente y conservar la terminal utilizable |
| Salir de la shell o elegir «Finalizar terminal» | Mostrar que terminó y permitir quitar la fila. Confirmar antes de interrumpir una sesión viva. No recrearla al iniciar |
| Reiniciar la máquina o perder el proceso | Conservar nombre y última carpeta conocida. Marcar «Interrumpida» y ofrecer abrir una shell nueva. Nunca repetir el comando del usuario |

El servicio mantiene las sesiones vivas mientras el sistema lo permita. Guardar
metadatos de la lista localmente fuera de los repositorios. Distinguir el
identificador propio de la sesión del identificador temporal del proceso.
Validar la identidad al reconectar. Evitar guardar entradas, argumentos completos,
variables de entorno o transcripciones en las preferencias o registros de Proofview.

## Reconocer agentes dentro de una sesión

Objetivo inicial con cinco perfiles, incluso si el usuario arranca el agente
escribiendo el comando en una shell ya abierta.

| Agente | Entrada de referencia para las pruebas |
| --- | --- |
| Codex | `codex` |
| Claude Code | `claude` |
| OpenCode | `opencode` |
| [Antigravity CLI](https://antigravity.google/docs/cheatsheet/) | `agy` |
| [Pi](https://docs.pi.dev/latest/cli-integration) | `pi` |

Separar tres datos en cada fila.

1. **Sesión**. Nombre elegido por el usuario, directorio y conexión. Un título
   emitido por el proceso nunca sobrescribe el nombre.
2. **Agente**. Reconocer el proceso en primer plano y los lanzadores validados
   de cada perfil. Para un intérprete como Node, comprobar el punto de entrada.
   Un argumento suelto, el nombre de carpeta o un texto impreso no bastan.
   Limpiar la identidad al cambiar de proceso.
3. **Actividad**. Preferir eventos explícitos del agente. Mostrar «Trabajando»,
   «Espera respuesta», «Listo» o «Error» solo con una señal compatible y actual.
   Si falta, conservar el nombre del agente con «Sin estado». Destacar las
   solicitudes de atención en segundo plano sin cambiar el foco. Nunca responder
   ni aprobar acciones automáticamente.

## Arquitectura propuesta

Evaluar primero [herdr-core](https://github.com/herdrdev/herdr-core) como
servicio local detrás de un adaptador. Su [API de cliente](https://github.com/herdrdev/herdr-core/blob/master/schema/README.md)
permite suscribirse a eventos, observar el proceso en primer plano y conectar
una vista a la pantalla y al flujo de una terminal. El servicio recibe estados
de programas que usan OSC 7501. La [detección propia de Herdr TUI](https://herdr.dev/tui/docs/agents/)
es independiente. Validar los cinco perfiles en Proofview antes de prometer
paridad. La elección del motor queda abierta hasta la prueba técnica.

- **Servicio por usuario.** Mantiene pseudoterminales y procesos fuera de GPUI.
  Limitar la lista a sesiones locales creadas por Proofview mediante identificadores
  y etiquetas propias. Suscribirse a metadatos de todas ellas y conectar el flujo
  interactivo solo a la visible. Al cambiar, desconectar la vista anterior.
  No importar otras sesiones de Herdr ni cerrar el servicio compartido al salir.
- **`crates/core`**. Tipos y reglas puras para identidad, estados, filtro y
  reconciliación. Definir puertos en `ports/` y coordinación en `application/`.
  Mantener el núcleo libre de dependencias y separado de la verificación.
- **`crates/adapters`**. Protocolo del servicio, eventos, persistencia, perfiles
  y motor de emulación de terminal. Evaluar un emulador VT existente. Entregar
  datos de pantalla para renderizar, sin incorporar GPUI. Acotar historial,
  memoria y frecuencia de repintado. Procesar E/S fuera del hilo de interfaz.
- **`crates/app`**. Conectar en `main.rs` un controlador global independiente
  del `Navigator` que se reinicia al cambiar de carpeta. En `ui/navigation/widgets.rs`
  dividir la barra en dos regiones. En `ui/mod.rs` separar la vista activa
  (revisión o terminal) de la disposición de revisión. Resolver foco y teclado
  antes de despachar atajos. Permitir acceso aun si se cancela el selector inicial
  de carpeta. Si falta el servicio, mantener usable el editor y explicar el error.

## Entregas y pruebas de aceptación

- **T0 · Prototipo descartable.** En un entorno de prueba propio evaluar
  versión, licencia, distribución y aislamiento del servicio y emulador. Abrir
  dos sesiones, ejecutar un contador, cerrar el cliente, volver a conectar y
  confirmar continuidad del mismo proceso y pantalla. Probar teclado, tamaño,
  historial y una aplicación interactiva. Documentar señales reales disponibles
  para cada agente. Si el servicio no cumple, evaluar un gestor local de PTY
  propio detrás del mismo puerto.
- **T1 · Barra y navegación con sesiones simuladas.** Crear, renombrar,
  filtrar y alternar entre 50 filas. Probar una ventana estrecha, dos proyectos
  y un borrador modificado. Restaurar exactamente el panel previo, incluso si
  estaba oculto. Verificar que una tecla llegue a un único destino.
- **T2 · Terminal interactiva y persistencia.** Integrar el motor elegido.
  Con dos proyectos y tres sesiones, cerrar completamente la GUI, reabrir en
  otro proyecto y confirmar que las tres siguen utilizables. Probar reconexión,
  pérdida de proceso, cierre explícito y archivo modificado externamente.
- **T3 · Cinco perfiles de agentes.** Probar entrada y salida desde la shell,
  lanzadores, nombres parecidos, estados desconocidos y avisos mientras se edita
  otro proyecto. Validar cada perfil con muestras propias y registrar qué estados
  soporta. El MVP termina aquí.

Mantener las pruebas habituales con servicios simulados, flujos de terminal
grabados para pruebas y datos desechables. Probar los procesos reales por
separado en un entorno autorizado. Ejecutar las suites de Flint y `make ci` por
entrega. T1 puede avanzar en paralelo al panel de extensiones si ambos comparten
una única decisión sobre la vista activa y el foco.

Se dejan para después las divisiones simultáneas, ventanas independientes del
sistema, máquinas remotas y reanudación de conversaciones tras reiniciar el equipo.

## Log
- L1: 2026-12-21, el usuario confirmó que no hace falta registrar su petición original: esta propuesta ya expresa lo que quiere implementar. Sus frases son la fuente de las Specs.
- L2: 2026-12-21, el usuario pidió convertir esta propuesta en documento ODD completo, igual que `workflow-extensions.md`. Se añadieron Specs, Tasks y Log; el texto de diseño no cambió.
- L3: 2026-12-21, «vamos con @odd/tasks/persistent-terminals.md». T0 en entorno aislado (entorno vacío, HOME/XDG propios, `HC_SESSION` propia; el Herdr del usuario no se tocó). `hc` 0.1.23 oficial (SHA-256 verificado, sin instalar), Apache-2.0, binario estático de 8,6 MB para Linux y macOS; compilarlo pide Zig 0.16. API JSON-RPC por socket Unix, en estado «preview». `master` ya tiene métodos (`network.*`) que la release no. Probado: mismo PID y contador tras cerrar el cliente, `server restart` y SIGKILL del core; historial, color, Unicode, redimensionado, Ctrl+C, vim en pantalla alternativa; eventos `created`, `foreground`, `size`; filtro por etiqueta aísla lista y eventos. Con `server stop` una terminal sin `keep` queda `finished`/`server_stop`. Una sesión de `hc` no es frontera de seguridad. No probado: reinicio real, cierre de sesión con systemd, macOS.
- L4: señales por agente (arranque sin iniciar sesión, sin enviar prompts). OpenCode y Pi: proceso y OSC 7501 `idle`. Claude Code: proceso `claude`, sin estado en la pantalla de arranque. Codex: `hc` no informa proceso porque `/proc/<pid>/cwd` está denegado (`comm` y `cmdline` sí se leen): T3 necesita lectura propia del proceso en primer plano. `node script codex` se informa como `node`. Antigravity CLI no está instalado. No observados: `working`, `blocked` y `done` reales.
- L5: propuesta para T2. Servicio `hc` detrás del puerto, con `HC_SESSION=proofview`, etiquetas propias y `keep` desactivado (`keep` abre una shell solo y puede reanudar programas; S6 pide ofrecerlo y no repetir comandos). Emulador `alacritty_terminal` 0.26.0 (Apache-2.0, Rust puro): reconstruyó pantalla e historial de una pintura real de `hc`. Abierto para T2: distribuir `hc` o exigirlo instalado; un evento `size` transitorio 200×120 al reconectar.
- L6: 2026-12-21, T1. Reglas de la lista en `proofview-core` (RED observado en `tests/terminals.rs`), controlador global `ui/terminals.rs` independiente del `Navigator`, barra dividida, vista de terminal y destino único de teclas. 4 pruebas de núcleo, 2 de rutas de teclado y 1 GPUI (borrador intacto y lista conservada al cambiar de proyecto); `make ci` verde. El riel se muestra también sin carpeta abierta. No probado a la vista: arrastre del separador, ventana estrecha, foco real y 50 filas en pantalla. La comprobación de cambios externos queda para T2, cuando algo pueda modificar archivos.
- L7: 2026-12-21, «Quiero que se pueda ver el diff a la derecha de la terminal, como la imagen que te pasé.» Reglas del patch en `proofview-core` (RED observado en `tests/diff.rs`), panel `ui/terminal_diff.rs` sobre el puerto `Navigation` existente (solo lectura, sin hooks ni filtros). Se lee al elegir la terminal, al volver a la ventana y con «Actualizar»; no se refresca solo mientras corre un proceso. Corte en 4000 líneas. Sin comprobar a la vista.
- L8: 2026-12-21, revisión `review-06c51cce925ef1b9` de L6-L7 aprobada y reconocida, sin bloqueantes. Corregido después: el foco tras renombrar o salir del filtro con la terminal visible y el clic dentro del renombrado (sin prueba automática: requiere ventana). Pendientes: cargas de diff superpuestas sin cancelar y trabajo sin tope con miles de cambios (R4-001/002, para T2); foco guardado inexistente (R4-003); diff combinado (R3); nombres y constantes (R2).
- L9: 2026-12-21, «Quiero que la pantalla este repartida mas o menos con esta proporcion…». Diff por defecto al 30%; pestañas con reglas en `proofview-core` (RED observado) y barra sobre el recuadro de la terminal. Clic para abrir, elegir y cerrar; sin atajos, porque la terminal con foco recibe todas las teclas. T2 debe crear un proceso de `hc` por pestaña.
- L10: 2026-12-21, «Exigí hc instalado y seguí con la terminal real».
- L11: 2026-12-21, «QUiero que una terminal se pueda cerrar, y que la ultima pestaña tambien tenga x, que te pregunte si queres cerrar la terminal cuando es la ultima, aceptar cancelar o no mostrar de nuevo (se cerrarian siempre al cerrar todas las ventanas)».
- L12: 2026-12-21, «No se puede hacer algo dentro del programa para las terminales?» y, ante la oferta de un servicio propio, «Sí, pasemos al servicio propio».
- L13: 2026-12-21, «Esto viene bien pero le hace falta mucha legibilidad y coloreado de texto»; «En este ejemplo se permite scrollear la lista de archivos alterados y los diffs son otro scroll aparte»; «como esta el "x more below" tambien quiero un indicador para arriba».
- L15: 2026-12-21, «EL logo de claude se ve bug, es como si hubiera una separacion de un pixel entre los caracteres, y creo que la terminal tiene algun problema de rendimiento, la noto medio lenta».
- L16: 2026-12-21, «Perdon me exprese mal, quise decir que el + para abrir una terminal y el de la ventana, tiene que ser mas grande porque no es legible».
- L17: 2026-12-21, «Ahh, entonces hacde falta algun indicador claro que te haga saber que el diff es de otro directorio».
- L18: 2026-12-21, «que la misma proporcion diff terminal se aplique par codigo y recuadro de tests y teoremas, tambien quiero una barra de scroll para ambos, asi puedo arrastrar y scrollear mas rapido si el scroll es demasiado amplio, tambien dale un min height considerable a la barra de scroll, para que no sea dificil de clickear».
- L19: 2026-12-21, «quiero poder hacer click derecho a los archivos del diff y poder clickear un open file u open diff para el git diff».
- L20: 2026-12-21, «El header no debe desaparecer cuando entras a las terminales».
- L21: 2026-12-21, rendimiento (S16), medido antes → después: eco de tecla en depuración 17,1 ms → 0,8 ms y en release 16,3 ms → 0,3 ms; cambiar de terminal 16 ms → <0,5 ms. Causas: sondeo por temporizador en la ventana, cuadro gastado en una pantalla sin cambios y espera de 20 ms al conectar. Sin verificar en pantalla: dibujo sobre rejilla, barras, menú y barra superior.
- L22: 2026-12-21, «CLAUDIO, el footer me desaparece cuando abro una terminal, eso no deberia ocurrir».
- L14: 2026-12-21, T2 (S2, S5-S7, S9, S13-S15): servicio propio (mismo binario, socket Unix privado) probado con procesos reales en entorno aislado (reconexión con el mismo PID, un solo servicio, fin del grupo de procesos, salida al quedar ocioso); cierre con modal y diff con dos scrolls y colores TOML/TypeScript; `make ci` verde (668 pruebas, 4 ignoradas). Sin comprobar a la vista, ni en macOS ni tras reinicio.
- L-atajo: 2026-12-21, «El shift enter para bajar de renglon no funciona en la terminal». Shift+Enter envía ESC CR (RED observado en `tests/terminal_service.rs`); un servicio ya en marcha conserva el comportamiento anterior.
- L-verificación: 2026-12-21, verificación independiente de T2: un bloqueante (un programa que ignora SIGHUP sobrevivía al cierre), corregido señalando toda la sesión (RED y GREEN con la prueba del verificador), y Ctrl+S ya no guarda el borrador oculto (sin prueba: requiere ventana). `make ci` verde. Pendiente: aspecto visual a mano, salida sin ventana que luego se lee como «Interrumpida», tamaño de redimensionado sin límite, hilo de escritura bloqueado y cargas de diff sin cancelar.
- L-prueba: 2026-12-21, «Funciona bien», tras probar a mano la versión con T2.
- L-T3: 2026-12-21, T3 (S8): perfiles por proceso en primer plano y estados solo por OSC 7501, protocolo 2 (RED en `tests/agents.rs`, `make ci` verde, 691 pruebas y 7 ignoradas); Claude Code, Codex, OpenCode y Pi reconocidos con el binario real, Antigravity sin verificar, `working`/`blocked`/`done`/`error` solo con scripts de prueba; sin comprobar a la vista.
- L-verificación-T3: 2026-12-21, verificación independiente: dos bloqueantes (agente alimentado por pipe no reconocido; argumentos sueltos y carpetas tomados como agente), corregidos con RED observado; `make ci` verde (693). Sin bloquear: estado perdido tras Ctrl+Z y `fg`; Error heredado si un script hace `exec` de otro agente; una pestaña oculta de la sesión visible no resalta su borde.
- L-scroll: 2026-12-21, «no puedo scrollear en la terminal, corregilo». La rueda no llegaba a programas que capturan el mouse: ahora se envía (SGR o X10), Shift+rueda siempre recorre el historial y el historial quedó cubierto por una prueba del servicio. Causa en la sesión real no confirmada. Revisión de T3 aprobada con hallazgos informativos.
- L-cierre: 2026-12-22, «para que sea interrupted, mejor que se cierre la terminal». Reemplaza parte de S2/S6: al reconectar, las pestañas sin proceso se cierran (y la terminal si queda vacía); un shell que no llega a abrir sigue mostrando el motivo.
