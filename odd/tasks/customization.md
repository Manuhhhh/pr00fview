# Pr00fview · Personalización completa
Objetivo: que el usuario elija fuente, colores del editor y de la terminal, y fondos para la terminal y para las vistas de texto.
Solo documentado; sin implementar. Rama por definir; entrega `ask-on-risk`; pruebas con `make test` (Flint) y `make ci` al cerrar cada tarea.

## Specs
Texto citado literalmente del pedido (L1). Lo marcado como «Supuesto» falta confirmarlo.
- S1: "opciones de personalizacion completa". Las opciones se cambian desde Configuración, se aplican sin reiniciar y se conservan al volver a abrir. Supuesto: cada opción puede volver a su valor predeterminado y el aspecto actual sigue siendo el predeterminado.
- S2: "desde fuente". Supuesto: familia y tamaño, por separado para las vistas de texto y para la terminal; incluye el interlineado. Una fuente que no está instalada cae a la predeterminada y lo avisa.
- S3: "hasta los colores del editor". Supuesto: fondo, texto, selección, cursor, números de línea, colores de sintaxis y colores de líneas agregadas y eliminadas.
- S4: "o de la terminal". Supuesto: texto, fondo, cursor, selección y los 16 colores ANSI. Los colores RGB que pide un programa se respetan.
- S5: "y un fondo para la terminal". El usuario elige un color o una imagen local (L2). Supuesto: la imagen tiene opacidad ajustable.
- S6: "Tambien fondo para el texto (que se veria al editar archivos, ver el diff, etc...". Color o imagen, igual que S5 (L2). Supuesto: configurable aparte, visible en el editor, el diff y las demás vistas de archivo. El color de las líneas agregadas y eliminadas sigue visible encima.
- S7 (supuesto): la personalización no oculta evidencia. Los estados de verificación conservan su símbolo y etiqueta, y siguen distinguiéndose con cualquier fondo o paleta.
- S8: "un regulador de brillo y opacidad del background", "o sea 2 reguladores", "nono, el color del fondo". Brillo y opacidad del color de fondo, por separado para texto y terminal; la ventana sigue opaca.
- S9: "quiero poder configurar un sonido cuando el agente termina la tareay cuando tiene una duda". Supuestos: apagado por defecto; sonido del sistema o archivo propio por evento; no suena la terminal en pantalla con la ventana enfocada (L11).

Aceptación común: el texto sigue siendo legible sobre un fondo (opacidad limitada o capa de atenuación), un archivo ausente o inválido deja el fondo liso con un aviso, y la imagen no se decodifica en el hilo de GPUI.

## Tasks
- [x] T1 (S1, S3, S4): centralizar colores y medidas en un solo lugar y persistir las preferencias. Sin cambio visible. Route: delegated. Commit: a8c0a91.
- [x] T2 (S2): fuente, tamaño e interlineado. Route: delegated. Commit: f3c51ad.
- [x] T3 (S3, S4, S7): colores del editor y de la terminal en Configuración. Route: delegated. Commit: 6359877, 0355cd2.
- [x] T4 (S5, S6): fondos de la terminal y de las vistas de texto. Route: delegated. Commit: 1fa776b, 0355cd2.
- [x] T5 (S8): brillo y opacidad del color de fondo. Route: inline. Commit: 1e1a3ac.
- [x] T6 (S9): sonidos de los agentes. Route: inline. Commit: b7772ad.

## Notas técnicas
- Los colores de la interfaz son constantes en `crates/app/src/ui/style.rs`, con literales sueltos (por ejemplo `SELECTION` en `terminal_diff.rs`).
- La terminal tiene sus propios `FONT_SIZE` y `LINE_HEIGHT` y dibuja celda por celda en `crates/app/src/ui/terminals/screen.rs`: cambiar la fuente obliga a recalcular el tamaño de la rejilla.
- `crates/adapters/src/preferences.rs` hoy guarda el idioma; es el punto de partida para persistir.
- Solapa con [editor-extensions](editor-extensions.md) S2/T3 («paletas de colores»). Supuesto: la centralización se hace una vez (T1 de este documento) y las paletas de extensiones aportan valores a las mismas opciones.

## Log
- L1: 2026-12-22, "documenta en odd opciones de personalizacion completa, desde fuente hasta los colores del editor o de la terminal y un fondo para la terminal. Tambien fondo para el texto (que se veria al editar archivos, ver el diff, etc..."
- L2: 2026-12-22, "podria ser una imagen o un color." Respuesta sobre qué es «fondo» en S5 y S6.
- L3: 2026-12-22, "necesito que sigas con todo lo de git review e implementes customization.md": autoriza implementar; los Supuestos se toman como válidos. Rama `feat/customization`, apilada sobre `feat/git-history`.
- L4: 2026-12-22, T1 y T2 entregadas; `make ci` pasa. Solo se aceptan familias monoespaciadas. Las pruebas de tipografía se vieron fallar; las del tema no. Los colores de íconos por tipo de archivo quedan en `style.rs`. Sin probar en la ventana. En el mismo tramo, 1b72ef9 corrige el bloqueante CRLF de git-review (preparar un bloque), con RED observado.
- L5: 2026-12-22, T3 y T4 entregadas; `make ci` pasa (912). `image` pasa a ser dependencia directa. Opacidad de imagen 5–40 % (20 % por defecto); límites 32 MiB y 8192 px. Límite conocido: sobre una imagen muy clara al 40 % el texto gris pierde contraste. Sin probar en la ventana.
- L6: 2026-12-22, verificación independiente: dos bloqueantes con un fondo claro (enunciados ilegibles sobre paneles oscuros; botones y líneas de parche invisibles en el panel Git), corregidos en 27515d4 con tres pruebas (RED, luego GREEN). Queda: en los campos de una línea, un cursor oscuro elegido no se ve; el color de cursor de terminal necesita reiniciar un servicio anterior; con imagen muy clara al 40 % baja el contraste.
- L7: 2026-12-22, pedido de S8. Supuesto: la opacidad mezcla el color elegido con el fondo diseñado; con el color predeterminado no cambia nada. Prueba vista fallar y luego pasar. Sin probar en la ventana.
- L8: 2026-12-22, "las imagenes no se colocan a pesar de estar cargadas hasta que altero alguna configuracion": abrir un workspace reiniciaba la navegación y descartaba las imágenes. Corregido con prueba (RED, luego GREEN).
- L9: 2026-12-22, pedido de S9. Claude Code 2.1.354 incluye OSC 7501 en su binario; no se observó una sesión real reportando estados. Sin probar en la ventana.
- L10: 2026-12-22, "Commitea mergea y pushea". Corrección de fondos de L8 en 4363954. Revisión nativa no requerida (riesgo medio, `under_budget`).
- L11: 2026-12-22, "Hace que no se dispare si tengo la ventana activa", "la ventana de terminal": S9 cambia; no suena la terminal que está en pantalla con la ventana enfocada. Las demás siguen sonando.
