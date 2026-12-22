# Menu bar header

Barra superior al estilo de Zed y VS Code. Se implementa cuando termine `explorer-context-menu` (mismos archivos). Entrega: `ask-on-risk`. Pruebas: `make ci`.

## Specs

- S1: «el headerme gustaria que imite al de zed o vscode», «no quites el logo  con el texto pr00fview»: barra compacta con el logo y «Pr00fview» a la izquierda, seguidos de menús de texto (File, Edit, View, Go, Run, Terminal, Help) que abren listas desplegables.
- S2 (supuesto): los menús solo ofrecen acciones que la app ya tiene, con su atajo a la vista; no se inventan funciones. Lo no disponible en el contexto aparece deshabilitado.
- S3 (supuesto): el selector Rust / Both / Lean y Verify siguen visibles a la derecha; el resto de los botones actuales pasa a los menús. La barra sigue visible en las terminales.
- S4 (supuesto): se manejan con mouse y teclado (Escape cierra; pasar a otro menú con uno abierto lo cambia); abierto, ninguna tecla actúa sobre el editor o la terminal.

## Tasks

- [x] T1 (S1-S4): barra de menús. Route: delegada.

## Log

- L1: 2026-12-22, «el headerme gustaria que imite al de zed o vscode: [capturas de ambos] de todas maneras no quites el logo  con el texto pr00fview».
- L2: 2026-12-22, T1 implementado (S1-S4) en `ui/menubar.rs`, sin commit: RED (5 pruebas de reglas fallando) y luego `make ci` en verde; no se abrió la GUI, así que el aspecto, el ancho angosto, el mouse y el bloqueo de teclado en ventana real quedan sin probar. Risk: none.
