# Explorer context menu

Menú de clic derecho sobre el árbol de archivos. Rama: `feat/explorer-context-menu` (sobre `feat/persistent-terminals`). Entrega: `ask-on-risk`. Pruebas: `make ci`; no usar `./flint` mientras la app del usuario esté abierta.

## Specs

- S1: clic derecho sobre archivos y carpetas del explorer (y sobre su zona vacía, para la raíz) abre un menú con, en este orden y separado por grupos: Nuevo archivo, Nueva carpeta · Revelar en explorador de archivos, Open in terminal · Cortar, Copiar, Pegar · Copy path, Copy relative path · Rename, Eliminar. Textos bilingües como el resto de la app. Se cierra con Escape o clic fuera, no se sale de la ventana y, abierto, ninguna tecla actúa sobre el editor ni la terminal.
- S2: Nuevo archivo / Nueva carpeta piden el nombre en el propio árbol, dentro de la carpeta pulsada (o la del archivo). Enter crea, Escape cancela. Un nombre vacío, con `/`, `.`, `..` o ya existente muestra el error y no crea nada. Un archivo nuevo se abre en el editor.
- S3: Rename edita el nombre en el árbol con las mismas reglas; nunca sobrescribe. Si el archivo renombrado, movido o su carpeta está abierto, el editor sigue al nuevo path sin perder el borrador.
- S4: Cortar / Copiar / Pegar para archivos y carpetas. Pegar sin nada copiado aparece deshabilitado. Nunca sobrescribe: ante un nombre ocupado crea `nombre copy`, `nombre copy 2`. No se puede pegar una carpeta dentro de sí misma. Cortar solo mueve al pegar.
- S5: Eliminar pide confirmación nombrando el archivo o carpeta y lo envía a la papelera del sistema; si la papelera no está disponible, informa y no borra. Nunca borra de forma permanente. Si hay un borrador sin guardar afectado, se avisa antes (supuesto: misma protección que al descartar).
- S6: Revelar abre el gestor de archivos del sistema en la carpeta que contiene el elemento. Open in terminal crea una terminal de Proofview en la carpeta pulsada (o la del archivo). Copy path copia la ruta absoluta; Copy relative path la relativa al proyecto.
- S7 (supuesto): ninguna operación sale del proyecto abierto, ni a través de enlaces simbólicos; sobre un enlace se actúa sobre el enlace, no sobre su destino. La raíz del proyecto no se puede renombrar, cortar ni eliminar. Un fallo se muestra con su motivo y el árbol se refresca. Ninguna operación inicia una verificación.
- S8: mantener el clic y arrastrar un archivo o carpeta para moverlo dentro o fuera de un directorio: soltarlo sobre una carpeta lo mueve adentro, sobre un archivo a la carpeta de ese archivo, y sobre la zona vacía a la raíz. Se ve qué carpeta lo va a recibir. Sigue las reglas de S3, S4 y S7 (nunca sobrescribe, no una carpeta dentro de sí misma, el editor sigue al archivo). Escape o soltar fuera del explorer cancela; un clic sin arrastre sigue abriendo como hoy. Ante un nombre ocupado informa y no mueve (supuesto). Mientras se arrastra, dejar el puntero cerca del borde superior o inferior del árbol lo desplaza de forma continua, más rápido cuanto más cerca; se detiene en los extremos, al salir de la franja y al soltar o cancelar, y la carpeta resaltada sigue al contenido.
- S9 (lectura del padre, supuesto): Ctrl+Z, solo cuando el explorer tiene el teclado, deshace la última operación de archivos (mover, renombrar, pegar copia, nuevo archivo/carpeta, eliminar), un paso por pulsación; en el editor sigue siendo deshacer texto y en la terminal llega al programa. El menú ofrece además «Deshacer <operación>», deshabilitado sin historial, como grupo final. Nunca destruye datos: no sobrescribe; una creación o copia va a la papelera solo si no cambió; un borrado restaura exactamente ese elemento de la papelera; si no es seguro, explica, no cambia nada y descarta el paso. Historial en memoria, por proyecto, de 50 pasos.

## Tasks

- [x] T1 (S1-S9): menú y operaciones. Route: delegada (contexto de la sesión). Commit: pending.

## Log

- L1: 2026-12-22, pedido original: «Hace pueda hacer click derecho en los archivos del explorer, para eliminar, copiar, cortar, pegegar, nuevo archivo, nueva carpeta, revelar en explorador de archivos open in terminal, copy path, copy relative path rename. Ordenalos».
- L2: 2026-12-22, «tambien mantener zlick y arrastrar para mover adentro o fuera de un directorio».
- L3: 2026-12-22, «y que scrollee automaticamente si llevo el mouse a un extremo».
- L4: 2026-12-22, «y que se pueda volver atras con ctrl z».
- L5: 2026-12-22, T1 implementada sin commit: `make ci` pasa (un test ajeno, `duplicates_and_dynamic_results_stay_unassigned_and_keep_failure_text`, falló una vez y pasó al repetir); papelera con crate `trash` 5 probada solo con HOME/XDG_DATA_HOME aislados; GUI sin probar; no se observó RED previo.
- L-verificación: 2026-12-22, verificación independiente: dos bloqueantes (deshacer un borrado entre discos dejaba un archivo vacío; pegar una carpeta de solo lectura fallaba y dejaba restos), corregidos; `make ci` verde (714). Sin bloquear: deshacer un movimiento no comprueba identidad; un archivo nuevo oculto o ignorado no aparece en el árbol; cambiar de proyecto descarta el historial.
- L-borrado: 2026-12-22, el verificador demostró pérdida de archivos al borrar carpetas con subcarpetas de solo lectura en otro disco o bind mount; ahora esas carpetas no se borran desde Proofview.
