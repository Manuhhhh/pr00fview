# Pr00fview · Paneles de extensiones
Objetivo: que una extensión agregue su propio panel al menú lateral, y una extensión SQL que lo use.
Rama: `feat/markdown-preview` (sobre trabajo sin commitear). Entrega: `ask-on-risk`. Pruebas: `./flint test --locked -p <paquete>`; `make ci` antes de publicar (riesgo alto, ítem 2).

## Specs
- S1: "Agreguemos soporte a las extensiones para poder agregar cosas en este menu lateral". Una extensión instalada declara un panel con su icono; el botón aparece en la barra lateral.
- S2: "Que cubra lo necesario commo para por ejemplo poder hacer un visualizador sql que te permita conectarte a una db, ver las tablas y datos, ejecutar solicitudes, crear algo, lo que sea, como un pgAdmin". El panel puede pedir datos (también secretos), listar en árbol, mostrar tablas grandes, ocupar el área principal y reaccionar a lo que hace el usuario.
- S3: "desarrolla la parte de las extensiones y esa extension de SQL en si". Y después: "que la extension SQL sea built in, se puede activar y desactivar". Supuesto: PostgreSQL y SQLite.
- S4: "tambien actualiza la skill de creacion de extensiones cuando termines".

## Tasks
- [x] T1 (S1, S2): bloques en el núcleo, protocolo y proceso en los adaptadores. Ruta: inline. Riesgo: ítem 2.
- [x] T2 (S1, S2): barra lateral, panel, área principal, campos y permiso. Ruta: inline.
- [x] T3 (S3): extensión SQL integrada, con encendido y apagado. Ruta: inline. Riesgo: ítem 5 (dependencias).
- [x] T4 (S4): skill y README. Ruta: inline.

## Log
- L1: 2026-12-23, peticiones citadas en S1 a S4 (textos originales completos).
- L2: diseño. El programa manda bloques en JSON, uno por línea, y Pr00fview los dibuja; no hay HTML ni web view. Usa el permiso por proyecto ligado a la huella de los archivos, como los LSP: nada corre hasta permitirlo y abrir el panel. Alternativa descartada: web view (pesada, otra superficie de ataque y otro estilo visual).
- L3: 2026-12-23, corrección textual: "que la extension SQL sea built in, se puede activar y desactivar". S3 pasa de instalable a integrada.
- L4: SQL se compila en Rust detrás del mismo puerto `PanelProgram`, así no necesita Node. Dependencias consultadas en crates.io y OSV el 2026-12-23, sin avisos abiertos en las versiones elegidas: `tokio-postgres` 0.7.19, `tokio-postgres-rustls` 0.14.0, `rustls` 0.23.49 (`aws-lc-rs`, porque `ring` está deprecado ahí), `rustls-native-certs` 0.8.5, `rusqlite` 0.44.0 (`bundled`), `tokio` 1.55 (ya estaba en el lock).
- L5: 2026-12-23, prueba a mano en un escritorio virtual aislado (SQLite y PostgreSQL 17 en un contenedor propio): conectar, árbol, filas, edición, consulta, cancelar, estructura, apagar y el ejemplo instalable con su permiso. Corregido lo que mostró: los espacios se perdían al escribir en un campo, los campos se estiraban, el error de conexión quedaba fuera de la vista, "Permitir…" se cortaba y un campo reemplazado perdía el teclado.
- L6: verificación con Flint: adaptadores 477, PostgreSQL real 4, app 420, núcleo completo; sin fallos. fmt, clippy y release con Cargo. Pendiente: `make ci` antes de publicar, SSL contra un servidor real y verificador independiente. Sin commits.
- L7: 2026-12-23, pedidos textuales: "mejoremos la UI del SQL, quiero que cuando abro salga un texto de que no hay conexiones, y un boton en el centro de agregar conexion o conectar o algo asi, que puedas rellenar un formulario y añadir. Cuando añadis ves todo lo de la DB y podes seleeccionar y añadir otras db's (otras conexiones)"; "Esto tiene que mejorar demasiado visualmente"; "tanto en UI como UX".
- L8: hecho: estado vacío centrado, formulario en el área principal, un solo árbol (conexión, base, esquema, tabla) con iconos, guías, búsqueda y acciones por fila, varias conexiones abiertas que conservan su estado, y títulos que dicen la base en uso. Protocolo ampliado sin romper lo anterior: `center`, `icon`, `compact`, `on`, `dim`, `actions`, `filters`. Las dos partes del panel se entregan juntas (antes un instante mostraba una nueva y otra vieja).
- L9: 2026-12-24, pedido textual: "Quiero que por defecto venga activa la extension SQL al instalar el editor". Activa para todos los proyectos si el usuario no eligió; apagarla queda guardado (formato 3 de `extensions.json`).
- L10: 2026-12-24, pedidos textuales: "quiero poder guardar la contraseña"; "si se complica, podes instalar una herramienta de cifrado para el editor y que las extensiones puedan usarla para guardar claves". Hecho con el llavero del sistema (`oo7`, ya presente por GPUI), por elección en el formulario; `sql.json` solo dice si hay una. No se complicó: no se instaló nada ni se abrió el llavero a otras extensiones.
