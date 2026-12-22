# Pr00fview · Visor de cambios, commits y pull requests
Propuesta para ampliar **Cambios de Git**. El primer recorrido permite revisar
lo que cambió, elegir qué incluir, crear un commit y compartir el enlace del PR
sin perder el contexto del editor.
Rama `feat/git-review`; entrega `ask-on-risk`; pruebas con `make test` (Flint) y `make ci` al cerrar cada entrega.
Previsión: más de 400 líneas; la división en PR se decide al publicar. La referencia es la captura del usuario y la
[vista de cambios de Zed](https://zed.dev/docs/git#project-diff).

## Specs
Texto citado literalmente de esta propuesta, que el usuario confirma como expresión de lo que quiere implementar (ver L1).
- S1: "Al pulsar el icono de Git, mostrar la lista de archivos del repositorio y abrir el último cambio seleccionado si sigue disponible o el primero de la lista."
- S2: "**Un clic en la fila** abre el diff del archivo en el centro." "**Editar el lado derecho** en la versión de trabajo."
- S3: "Preparé el cambio de `10` a `20` en una línea. Después un agente la cambió a `30` en disco. La misma ruta aparece dos veces. «Preparados» muestra `10 → 20`. «Sin preparar» muestra `20 → 30`. Al hacer commit queda `20` en el historial y `30` en el archivo."
- S4: "Seleccionar una fila solo abre la comparación. La casilla prepara o retira el archivo."
- S5: "Al actuar, volver a comprobar repositorio, rama, HEAD, índice y, para preparar, el contenido guardado relevante."
- S6: "Crear el commit local con el índice revisado." "Nunca forzar el envío."
- S7: "**Crear PR** abre una vista previa con repositorio remoto, rama de origen, rama de destino, título, descripción y opción «Borrador»."
- S8: "**Commits**. Empezar por la rama actual." "**PR**. Consultar abiertos, borradores, fusionados y cerrados."
- S9: "Quedan fuera del primer alcance resolver conflictos, hacer merge, rebase o push forzado."
- S10 (L7, amplía S2, tarea T1): "Tambien poder scrollear para abajo y ver los otros archivos y que se refleje el archivo en el que estoy como seleccionado o marcado en la barra lateral, que tengas separadores con el nombre del archivo, los datos de las lineas y un open file que te lleva a esa parte del codigo". Supuesto: en el scroll continuo, el lado derecho es editable en el archivo activo; "los datos de las lineas" son las líneas agregadas y quitadas y su ubicación.

## Tasks
Detalle y criterios de cierre en la sección de entregas. Ruta: parent inline salvo disparador de writer.
- [x] T0 (S1, S3): estado real y barra izquierda. Route: inline (entregas dependientes, sin trigger de writer). Commit: 9096401, 6c4de73.
- [x] T1 (S2, S10): visor editable. Route: delegated (un writer; respaldo de contexto del parent). Commit: 5bee32c.
- [x] T2 (S3-S6): preparación y commit local, por archivo y por bloque. Route: inline y delegated. Commit: 3a0d703, d609050, e76987e. Alto riesgo (ítem 1, escrituras al índice del repositorio).
- [x] T3 (S6, S7): publicación y enlaces. Route: inline. Commit: 196b9a3, 7fff437. «Ver commit» pasa a T4a. Alto riesgo (ítem 1, efectos externos).
- [x] T4a (S8, parte de S6 «Ver commit»): historial local de commits. Route: delegated. Commit: c31b3fb, 99920c9. Alto riesgo (ítem 2, leer repositorios ajenos sin ejecutar programas): verificación independiente.
- [x] T4b (S7, S8): PR de GitHub, crear y consultar. Route: delegated. Commit: e374c59, cf92a05. Alto riesgo (ítems 1 y 4): verificación independiente.

## Diseño

## Recorrido en la ventana

Al pulsar el icono de Git, mostrar la lista de archivos del repositorio y abrir
el último cambio seleccionado si sigue disponible o el primero de la lista.
Ejemplo ilustrativo con un archivo parcialmente preparado.

```text
 Cambios  Historial      │ grid.ts      +1 −1     ↑ ↓   Dividido ▾   Abrir archivo
 feat/grid            ↻  │ Índice                        Trabajo
 Buscar archivos…        │  8  function size() {         8  function size() {
 ▾ Preparados  1         │  9 −  return 20               9 +  return 30
   ✓ grid.ts       +1 −1 │ 10  }                        10  }
 ▾ Sin preparar  1       │                                  Preparar bloque
 ▌ □ grid.ts       +1 −1 │
 ▾ Nuevos  1             │
   □ grid.test.ts  +2    │
 Mensaje del commit…     │
 Commit (1) ▾   Crear PR │
 ─────────────────────── │
 Terminales            + │
   API · Codex           │
   Web · Pi              │
```

- **Git en la barra izquierda**, en lugar del explorador, encima de las
  [terminales](persistent-terminals.md). La lista tiene scroll propio. Fijar
  la rama y los filtros arriba y los controles de commit al pie de esa región.
  En poca altura permitir plegar el formulario.
- El diff usa todo el ancho restante. Ocultar temporalmente el
  [panel de revisión](workflow-extensions.md) y restaurarlo al volver al código.
  Una terminal sigue usando todo el espacio a la derecha de la barra izquierda.
  Al volver desde una terminal, recuperar la vista Git si era la activa,
  comprobar si hubo cambios externos y conservar los borradores.
- **Un clic en la fila** abre el diff del archivo en el centro. Mostrar números
  reales por lado, colores de sintaxis, signos +/−, fondo verde o rojo y énfasis
  en las palabras modificadas. Alinear las líneas con espacios visuales sin
  numerar. Sincronizar el desplazamiento vertical. Permitir expandir contexto,
  saltar al bloque anterior o siguiente y elegir vista unificada en poco espacio.
- **Editar el lado derecho** en la versión de trabajo. Compartir el borrador,
  el cursor y deshacer con el editor normal. Recalcular los bloques tras una
  pausa breve, conservando la posición. Diferenciar el borrador del contenido
  guardado y pedir guardar antes de preparar esa versión. El índice, los
  commits y las revisiones remotas se muestran en modo lectura.
- **Abrir archivo** lleva al editor normal en la línea correspondiente.
  Si la línea se eliminó, ir al contexto más cercano. Si se borró el archivo,
  ofrecer consultar la versión anterior. Al cambiar de documento con un borrador
  pendiente, mantener la protección existente contra pérdida de cambios.
- Con el árbol limpio mostrar la rama y accesos al historial y a crear un PR
  si hay commits para proponer. Distinguir repositorio limpio de Git no
  disponible, error de lectura o carpeta sin repositorio.

## Qué se compara

| Selección | Izquierda | Derecha | Acción |
| --- | --- | --- | --- |
| Sin preparar | Índice | Archivo de trabajo | Preparar archivo o bloque guardado |
| Preparados | Último commit (`HEAD`) | Índice | Quitar de preparados sin perder la edición |
| Nuevos | Vacío | Archivo de trabajo | Incluir archivo |
| Commit histórico | Padre elegido | Commit seleccionado | Inspeccionar y copiar SHA |
| PR | Base común | Último commit de la rama propuesta | Revisar la propuesta y abrir su enlace |

Si todavía no hay commits, usar el árbol vacío como base. Para eliminaciones
dejar el lado derecho vacío. Mostrar ambas rutas de un cambio de nombre.
Para binarios, submódulos, enlaces y cambios de permisos mostrar metadatos
y acciones compatibles. Identificar conflictos por separado y bloquear el
commit normal mientras haya conflictos sin resolver.

**Caso de aceptación clave.** Preparé el cambio de `10` a `20` en una línea.
Después un agente la cambió a `30` en disco. La misma ruta aparece dos veces.
«Preparados» muestra `10 → 20`. «Sin preparar» muestra `20 → 30`. Al hacer
commit queda `20` en el historial y `30` en el archivo. Esta prueba amplía el
[caso actual del adaptador](../../crates/adapters/tests/navigation.rs).

## De una revisión a un commit

1. Seleccionar una fila solo abre la comparación. La casilla prepara o retira
   el archivo. Los controles del bloque permiten preparar una parte. Mostrar
   selección parcial, recuentos por grupo y el alcance de «Preparar todo».
   Incluir archivos nuevos mediante selección explícita.
2. En el pie mostrar rama, mensaje y **Commit de preparados (N)**. Revisar
   todos los archivos incluidos, incluso si un filtro los oculta o se abrió
   solo una subcarpeta del repositorio. Un índice vacío o un mensaje vacío
   deshabilitan el botón. Conservar el mensaje si falla. Si el índice incluye
   rutas fuera de la carpeta abierta, mostrarlas antes de confirmar el alcance
   del commit. Bloquear la acción si no se puede revisar el índice completo.
3. Al actuar, volver a comprobar repositorio, rama, HEAD, índice y, para
   preparar, el contenido guardado relevante. Si cambiaron desde la revisión,
   actualizar la comparación y pedir revisar la selección. Serializar las
   escrituras de Pr00fview por repositorio y comprobar el resultado real.
4. Crear el commit local con el índice revisado. Mostrar un resultado navegable
   con **Ver commit**, **Copiar SHA** y **Publicar rama**. Permitir **Commit y
   publicar** como acción explícita. Si falta el remoto o falla la publicación,
   conservar el commit y ofrecer reintentar solo el paso pendiente.
5. El SHA abre el detalle local inmediatamente, incluso sin conexión. Al
   confirmar el commit en el servidor, habilitar **Abrir en el navegador** y
   **Copiar enlace**. Distinguir «Solo local» de «Publicación sin confirmar».

## Publicar y crear un PR

- **Crear PR** abre una vista previa con repositorio remoto, rama de origen,
  rama de destino, título, descripción y opción «Borrador». Proponer la rama
  predeterminada del remoto como destino. Si se trabaja sobre ella, ofrecer
  crear una rama con nombre antes del commit o desde el commit local actual,
  sin reescribir ramas. Verificar que origen y destino sean distintos.
- Mostrar los commits y archivos de toda la propuesta respecto de la base
  común, incluidos commits anteriores. Señalar qué cambios locales quedan
  fuera. Si la base está desactualizada, ofrecer actualizar las referencias.
  No reutilizar el diff de trabajo como vista previa del PR.
- Comprobar si ya existe un PR abierto para ese origen y destino. Ofrecer
  abrirlo y publicar los commits pendientes en la misma rama. Si hace falta
  subir la rama nueva, indicar **Publicar rama y crear PR**. Nunca forzar el
  envío. Si cambió la rama remota, detenerse y mostrar el motivo.
- Al crear el PR mostrar número, título y acciones **Ver detalle**, **Abrir**
  y **Copiar enlace**. Usar la URL del proveedor. Si se perdió la respuesta,
  consultar antes de reintentar para evitar duplicados. Si el envío funcionó
  pero el PR falló, mantener el formulario y reintentar solo la creación.

## Historial por repositorio

- **Commits**. Empezar por la rama actual. Permitir buscar por mensaje, autor
  o SHA y filtrar por archivo. Cada fila muestra asunto, autor, fecha, SHA
  corto y publicación conocida. Al elegirla abrir los archivos de ese commit
  con el mismo visor. Para un merge, indicar el padre comparado y permitir
  cambiarlo. La lista local funciona sin red.
- **PR**. Consultar abiertos, borradores, fusionados y cerrados. Mostrar número,
  título, ramas, autor, estado, última actualización y enlace. Abrir la lista
  de archivos del PR cuando estén disponibles las revisiones. Marcar resultados
  parciales y mantener accesible el enlace remoto.
- Paginar las listas. Obtener el historial de Git y del proveedor para incluir
  acciones hechas desde otras aplicaciones. Recordar la última vista por
  repositorio, con filtros separados. Si no hay red, identificar cuándo se
  actualizaron los datos remotos o indicar que no están disponibles.

## Cambios técnicos

- **Lectura.** Hoy [Navigation](../../crates/core/src/ports/navigation.rs)
  expone ruta, estado y un parche de texto. El [adaptador](../../crates/adapters/src/navigation.rs)
  combina cambios contra HEAD. Mantener esa API de navegación y sumar un puerto
  Git de lectura con estados de índice y trabajo por separado, revisiones,
  bloques, números de línea y estadísticas. Referencias de [estado](https://git-scm.com/docs/git-status)
  y [comparaciones](https://git-scm.com/docs/git-diff). Mantener las restricciones
  actuales sobre filtros, programas de diff y ejecución al abrir un repositorio.
- **Dominio y aplicación.** En `crates/core`, sin dependencias, modelar la
  comparación y el mapa entre filas visibles y líneas del documento. Separar
  lectura, escritura local, publicación y proveedor de PR. Registrar el contexto
  de cada solicitud y rechazar respuestas tardías de otra selección o proyecto.
- **Escritura.** En `crates/adapters` separar los comandos explícitos de las
  lecturas defensivas. Respetar firma y hooks del usuario en repositorios de
  confianza. Mostrar fallos de identidad, firma, hooks, permisos, conflictos y
  ramas protegidas. No omitir controles silenciosamente. Evitar operaciones
  implícitas al navegar, descartar cambios en disco o sustituir el índice completo
  para preparar un bloque. Ver [semántica de commit](https://git-scm.com/docs/git-commit).
- **GitHub primero.** Usar la autenticación existente de GitHub CLI para
  [crear](https://cli.github.com/manual/gh_pr_create) y
  [listar PR](https://cli.github.com/manual/gh_pr_list). Especificar repositorio,
  base y origen para separar publicación y creación. Consultar el
  [commit remoto](https://docs.github.com/en/rest/commits/commits#get-a-commit)
  para obtener el enlace. Si falta `gh` o la sesión expiró, explicar cómo
  habilitar GitHub y conservar las funciones locales. Evitar guardar tokens.
  Empezar con ramas del mismo repositorio. Dejar forks y GitLab para después.
- **GPUI.** Ampliar `Panel::Git` en `ui/navigation/widgets.rs` y reemplazar
  el `Preview` de líneas planas de `ui/navigation/mod.rs` por una vista de diff
  con el editor existente. Las filas de alineación nunca entran en el texto
  guardado. Calcular comparaciones, sintaxis y operaciones de Git en segundo
  plano. Virtualizar filas y dar una vista limitada para archivos grandes.

## Entregas y pruebas

- **T0 · Estado real y barra izquierda.** Repositorios desechables con
  archivos nuevos, borrados, renombrados, binarios, conflictos, primer commit
  y cambios parciales. Probar rutas con espacios, ramas sin remoto y filtros
  de Git. Conservar la prueba del diff combinado existente.
- **T1 · Visor editable.** Dividido y unificado, alineación, sintaxis,
  navegación y guardado. Probar insertar y borrar líneas, deshacer, pegar,
  cambiar de archivo, volver desde una terminal y recibir una edición externa.
  Verificar el archivo guardado byte por byte.
- **T2 · Preparación y commit local.** Primero por archivo, después por
  bloque. Validar el caso 10/20/30, índice cambiado por otro proceso y fallo
  de un hook de prueba. Incluir mensaje recuperable, detalle e historial local.
- **T3 · Publicación y enlaces.** Con remoto local desechable y GitHub
  simulado, probar envío aceptado, rechazo y falta de conexión. Verificar que
  el enlace apunta al SHA correcto y reintentar sin repetir el commit.
- **T4 · PR e historial de GitHub.** Probar borrador, PR existente, ramas
  sin diferencias, envío exitoso seguido de fallo, respuesta perdida, enlaces e
  historial tras reiniciar. Validar el recorrido completo sin publicar en
  repositorios reales durante la suite habitual.

Cerrar cada entrega con pruebas enfocadas de Flint y `make ci`. Reservar la
publicación real para una prueba expresamente autorizada. Quedan fuera del
primer alcance resolver conflictos, hacer merge, rebase o push forzado.

## Log
- L1: 2026-12-21, el usuario confirmó que no hace falta registrar su petición original: esta propuesta ya expresa lo que quiere implementar. Sus frases son la fuente de las Specs.
- L2: 2026-12-21, el usuario pidió convertir esta propuesta en documento ODD completo, igual que `workflow-extensions.md`. Se añadieron Specs, Tasks y Log; el texto de diseño no cambió.
- L3: dependencias: depende de `persistent-terminals.md` (barra izquierda y vista activa) y de `workflow-extensions.md` (panel que se oculta temporalmente).
- L4: 2026-12-22, "vamos con @odd/tasks/git-review.md": autoriza implementar. Se empieza por T0. Supuesto: hasta que T1 traiga el visor editable, T0 muestra el parche de Git en el centro en modo lectura, porque S1 pide abrir un diff al pulsar el icono y el overlay actual taparía la lista.
- L5: 2026-12-22, T0 cerrada. RED: `./flint test -p verify-core --test git` no compilaba sin el puerto. GREEN: 4 pruebas del adaptador, la de la UI (`git_tests.rs`) y la del menú; `make ci` pasa. La prueba de UI se escribió antes del código pero no se ejecutó en rojo. Cubre S1 y la parte de comparación de S3; el commit de S3 queda para T2. Riesgo: ninguno (solo lectura). Sin revisar a ojo en la ventana. Sin revisión nativa: pendiente de evaluar. Siguiente: T1.
- L6: 2026-12-22, evaluación nativa desde `master`: riesgo medio, `review_due: false` (`under_budget`). Queda pendiente junto con T1.
- L7: 2026-12-22, el usuario, durante T1: "lo que necesito es que la linea en si tenga color"; "y que se vea la numeracion por linea, asi se en que parte del archivo queda eso" (ambas ya en S2); y el pedido citado en S10.
- L8: 2026-12-22, T1 entregada por el writer y `make ci` repetido por el parent. Cubre S2 y S10. Límites: la columna vieja no se puede seleccionar, sin scroll horizontal, el filtro lateral no filtra las secciones, archivos de más de 2 MB muestran el parche; unas 3.100 líneas, muy por encima de la previsión. Sin prueba visual. Riesgo: ítems 4 y 6; verificador independiente y revisión nativa en curso. Siguiente: T2.
- L9: 2026-12-22, verificador independiente sobre `5bee32c`: tres bloqueantes (cursor movido por una pulsación cancelada, descarte aceptado para un binario reutilizado en otro archivo, «Open file» sin descontar el encabezado). Corregidos en `bdcf925` con sus tres pruebas (RED, luego GREEN). `make ci` pasa con las tres ramas unidas. Pendiente, no bloqueante: una apertura tardía puede reemplazar la última elección; una recomparación pendiente podría aplicar el lado viejo anterior; desplegar contexto lo abre en todos los archivos; con el borrador fuera de pantalla no actúa Ctrl+S. Revisión nativa: debida por riesgo alto y todavía sin iniciar.
- L10: 2026-12-22, el usuario sobre el visor: "no me gustan esas palabras resaltada que solo se resalte la linea". Reemplaza el "énfasis en las palabras modificadas" del diseño (S2): solo se colorea el renglón.
- L11: 2026-12-22, "vamos con la siguiente tarea de git-review: preparar archivos y commitear". Entregado en 3a0d703: preparar y quitar por archivo y por grupo, commit con hooks y firma del usuario, comprobación previa de rama, HEAD, índice y archivo, aviso de rutas preparadas fuera de la carpeta, copiar SHA. RED: las pruebas del adaptador se escribieron antes del puerto y no compilaban; no se ejecutaron en rojo. GREEN: 6 del adaptador (incluye 10/20/30) y 2 de UI; `make ci` pasa. Sin probar en la ventana. Quedan preparar por bloque, «Ver commit» y «Commit y publicar» (T3). Riesgo: ítem 1; verificador independiente a continuación.
- L12: 2026-12-22, verificador independiente sobre `3a0d703`: seis bloqueantes (preparar un borrado arrastraba la carpeta que lo reemplazó; repositorio anidado movido sin detectar; rutas externas mal listadas con `diff.relative`; un archivo ilegible rompía el panel; etiqueta con nombre de rama bloqueaba escrituras; archivo versionado en carpeta ignorada daba error). Corregidos en d609050 con sus pruebas (RED 6, GREEN 13). Pendiente, no bloqueante: un hook que deja un proceso en segundo plano demora o traba la respuesta; «Preparar todos» incluye lo que oculta el filtro.
- L13: 2026-12-22, "vamos con la siguiente tarea de git-review: publicar". Entregado en 196b9a3 en `feat/git-publish`: publicar el commit mostrado bajo el nombre de su rama, sin forzar nunca; «Commit y publicar»; publicación sin confirmar y reintento solo del envío; abrir y copiar enlace en GitHub y GitLab. Las pruebas usan un remoto local desechable; no se publicó nada real. La creación de PR (parte de S7) queda en T4. GREEN: 4 del adaptador, 1 de dominio, 1 de UI; `make ci` pasa. Sin probar en la ventana.
- L14: 2026-12-22, verificación independiente de T3: cuatro fallas (publicación perdida con un commit lento, dos direcciones de envío, rama fuera del fetch, `pushRemote` inexistente), corregidas en 7fff437 con pruebas; `make ci` pasa.
- L15: 2026-12-22, "vamos con la siguiente tarea de git-review: pull requests e historial". T4 se divide en T4a (historial local) y T4b (PR), en ese orden porque comparten el panel. Rama `feat/git-history`.
- L16: 2026-12-22, T4a entregada por el writer; `make ci` pasa. RED en el adaptador (fallo de compilación y un error real con `--numstat`); las pruebas de UI no se vieron en rojo. Límites: «publicado» según las referencias del último envío o descarga; el filtro por archivo no sigue renombres; SHA desde 4 caracteres; solo se recuerda la vista Cambios/Historial. Sin probar en la ventana.
- L17: 2026-12-22, "Me voy a ir a dormir, necesito que sigas con todo lo de git review e implementes customization.md intenta no usar comandos que me pidan autorizacoin (rm en tmp)".
- L18: 2026-12-22, verificador de T4a: un bloqueante (`diff.submodule=diff` ejecutaba el `diff.external` del submódulo, también en Cambios desde antes), corregido en 299b070 (RED observado).
- L19: 2026-12-22, T4b entregada por el writer; `make ci` pasa (874). Parcial: la lista de PR no se conserva al reiniciar; crear rama solo desde el formulario de PR; no se muestran archivos de un PR cerrado sin commits locales. «Abiertos» excluye borradores. Sin probar contra un GitHub real ni en la ventana.
- L20: 2026-12-22, preparar y quitar por bloque en e76987e; verificador de T4b: se publicaba aunque el destino no existiera en el remoto (62e87ad) y el título quedaba «main» (bbeadcb), ambos con RED observado. `make ci` pasa (885). Sin probar en la ventana.
