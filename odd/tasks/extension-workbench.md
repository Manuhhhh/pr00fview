# Pr00fview · Extensiones como Visual Studio
Objetivo: que un desarrollador de .NET encuentre cada cosa donde la espera viniendo de Visual Studio.
Ramas: `feat/extension-workbench` (proofview) y `feat/solution-explorer` (pr00fview-dotnet). Entrega: `ask-on-risk`. Pruebas: `./flint test --locked -p <paquete>`, `npm test`; `make ci` antes de publicar.

## Specs
- S1: "Podes intentar hacer la experiencia lo mas similar a visual studio? quiero poder recibir desarrolladores de .NET y que se sientan familiarizados con la ubicacion de las cosas".
- S2: "[Image #16] donde deberia poder instalar dependencias": agregar un paquete tiene que encontrarse desde el proyecto, en el árbol.
- S3: "[Image #17] Si algo fuera en el header podes añadir soporte a las extensiones para que agreguen opciones o cosas alhi" (la imagen es la barra con File, Edit, View, Go, Run, Terminal, Help y el selector de workspace).
- Supuestos: click derecho en cada nodo del árbol; `Dependencies` y archivos en el árbol; configuración, inicio y ▶ en el header; Error List y Output abajo, sin tapar el código; nombres de Visual Studio.

## Tasks
- [x] T1 (S1, S2): protocolo: menú en los ítems, lugar `bottom`, abrir un archivo en una línea, ítem en negrita. Ruta: inline. Riesgo: ítem 3.
- [x] T2 (S3): lugar `header` con menús, selects y botones, y arranque con el proyecto. Ruta: inline. Riesgo: ítem 2.
- [x] T3 (S1, S2, S3): pr00fview-dotnet usa todo eso. Ruta: inline.
- [x] T4: README, skill y ejemplo; prueba en la app real.

## Log
- L1: 2026-12-25, pedidos textuales citados en S1 a S3 (completos).
- L2: diseño. Dos lugares nuevos (`header`, `bottom`), menús por ítem, `open` y `features` en el saludo, para que un programa sepa qué puede mandar a un Pr00fview anterior. Con `"header": true` el programa arranca al abrir el proyecto, con el permiso ya dado; el texto del permiso lo dice.
- L3: el panel de .NET pasa a Solution Explorer con menús, header, Error List y Output abajo. Sin `features` conserva los controles al costado y las pestañas sobre el código.
- L4: verificación: adaptadores (panels 12, sql 6), app completa, clippy y fmt; `npm test` 46 en pr00fview-dotnet; `check/modern.mjs` con el SDK y NuGet reales (modo compatible); prueba a mano en la app real con el mouse: header, menús, compilar, Error List, abrir archivo y NuGet. Las flechas y Escape de los menús solo con tests: el escritorio virtual no entrega teclas.
- L5: pendiente: `make ci` antes de publicar; publicar e instalar las dos partes.
- L6: la revisión nativa de 2c2b506 aprobó sin bloqueos; se corrigieron sus avisos (franja no pedida que tapaba la terminal, respuesta perdida al cerrar la franja, menú que volvía solo, salida larga, alto en ventanas chicas), con 4 tests nuevos.
