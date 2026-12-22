# Pr00fview · Extensiones de editor
Objetivo: soportar por extensiones iconos de archivo, paletas de colores, coloreado, LSP de lenguajes y linters.
Rama: `feat/editor-extensions`. Estado: T1 a T6 hechas. Entrega: `ask-on-risk`. Pruebas: `make test`, cierre con `make ci`.

Relacionado y no repetido aquí:
- Tests, propiedades y teoremas: [workflow-extensions](workflow-extensions.md) (T0 a T4 hechas; T5 pendiente de verificación y revisión).
- Coloreado de Rust y Lean: [syntax-highlight](syntax-highlight.md) (hecho).

## Specs
Peticiones citadas de L1. Los puntos marcados como «Supuesto» no los pidió el usuario y quedan por confirmar.
- S1: "poder tener iconos a determinados formatos de archivo". Una extensión asocia formatos de archivo con iconos. Sin extensión, o si falla, la vista queda como hoy. Supuesto: el formato se reconoce por nombre o sufijo y los iconos se ven en el explorador y en las pestañas.
- S2: "paletas de colores". Una extensión aporta paletas. Supuesto: la paleta cubre toda la interfaz, se elige en Configuración y la monocroma sigue siendo la predeterminada. Esto reemplaza «The rest of the UI stays monochrome» (S6 de syntax-highlight).
- S3: "colorear [...] de lenguajes". El coloreado deja de limitarse a Rust y Lean: el lenguaje lo declara la gramática instalada. Supuesto: se mantiene el formato actual (`*.sublime-syntax` y `*.tmTheme`).
- S4: "o tener LSP de lenguajes". Una extensión declara un servidor LSP para un lenguaje. Supuesto: la primera entrega cubre diagnósticos, hover e ir a la definición; completado y refactorizaciones quedan fuera.
- S5: "integracion con linters". Una extensión declara un linter para un lenguaje y sus hallazgos se ven junto al código. Supuesto: se ejecuta con una acción explícita, como los tests, no al abrir ni al guardar; muestra archivo, línea, severidad y mensaje; no aplica correcciones automáticas.
- S6: "el soporte que ya existe a determinadas cosas, se migre al formato de extension como si fuera una extension estandar o nativa". Lo que hoy viene integrado pasa a declararse como extensión nativa: mismo formato, incluida con Pr00fview y visible en Configuración → Extensiones, sin cambiar lo que hace hoy. Supuesto: se comparte el formato, no la forma de ejecutar; las nativas siguen compiladas dentro de Pr00fview.

## Tasks
- [x] T1 (S3): coloreado de cualquier lenguaje con gramática instalada. Ruta: inline. Commit: 44ceb15, 0af49d3
- [x] T2 (S1): iconos por formato de archivo. Ruta: inline. Commit: 43893f8
- [x] T3 (S2): paletas de colores y selector. Ruta: inline. Commit: 90b68a7, b1f7209
- [x] T4 (S4): cliente LSP y declaración de servidores. Ruta: inline + verificación independiente. Commit: f129002, 6cbd8b9, 20c699a, d7ad5b1.
- [x] T5 (S5): declaración de linters, ejecución y diagnósticos en el editor. Ruta: inline + verificación independiente. Commit: c99cc56, 2aed62c. Alto riesgo (ítem 2): commit propio.
- [x] T6 (S6): migrar el soporte existente a extensiones nativas, sin cambio de comportamiento. Ruta: inline + verificación independiente. Commit: 8fda797 y su corrección. Alto riesgo (ítem 3).

## Diseño

### Dos clases de extensión
| Clase | Contenido | Permiso |
| --- | --- | --- |
| Datos (S1, S2, S3) | Gramáticas, temas, iconos | Instalar alcanza: no se ejecuta nada |
| Programa (S4, S5) | Servidor LSP, linter | Permiso explícito por proyecto |

Para S4 y S5 se propone reutilizar el permiso por proyecto, ligado a la huella de los archivos, que ya usan los proveedores instalables (`crates/adapters/src/external.rs`). La huella no cubre lo que el servidor cargue desde fuera de su carpeta: un servidor LSP suele ejecutar código del proyecto (por ejemplo, `build.rs` o macros), así que el permiso debe decirlo.

### Extensiones nativas (S6)
| Hoy integrado | Aporta como extensión |
| --- | --- |
| Rust + Aeneas + Lean | Contratos, verificación y evidencia |
| Lean nativo | Catálogo de teoremas y coloreado (`extensions/lean4`) |
| Vitest | Tests |
| TLA-ts | Propiedades |
| Coloreado de Rust (sintaxis de syntect) | Coloreado |
| Aspecto monocromo | Paleta predeterminada |

- Se conservan los identificadores actuales (p. ej. `lean`) para no perder preferencias por proyecto.
- Las nativas vienen disponibles sin instalar y no piden el permiso de los programas externos; las acciones que hoy piden confirmación la siguen pidiendo.
- Declararse como extensión no da privilegios de evidencia: solo el evaluador Lean nativo otorga `Proved`, y ninguna extensión de terceros puede hacerlo.
- La preservación se prueba antes de migrar: pruebas que fijen el comportamiento actual, incluidos códigos de salida de la CLI.

### Reglas comunes
- Una extensión rota se informa y no impide abrir ni revisar.
- Instalar nunca ejecuta ni sigue enlaces simbólicos, y aplica límites de tamaño y cantidad.
- `pr00fview-core` sigue sin dependencias: tipos en `domain/`, puertos en `ports/`, lectura y procesos en `crates/adapters`, pintado en `crates/app/src/ui/`.
- Nada de lectura, linters ni LSP en el hilo GPUI; descartar respuestas tardías.
- Linters y LSP comparten un mismo tipo de diagnóstico y su presentación; cada uno indica su origen.
- Un diagnóstico del LSP o de un linter no es evidencia: nunca cambia un veredicto ni otorga `Proved`.

### Por resolver antes de implementar
- Hoy hay dos directorios: `pr00fview/extensions` (coloreado) y `pr00fview/providers` (proveedores). Decidir si se unifican bajo un solo manifiesto o conviven.
- T2 (resuelto): GPUI 0.3.0 decodifica SVG y PNG con color fuera del hilo de interfaz. Formato: `icons.json` en la carpeta de la extensión.
- T3 (resuelto): los colores de la interfaz se leen por rol (`ink::`) desde `theme.rs`; los de tipo de archivo siguen fijos en `style.rs`. Formato: `palettes.json`.
- T4: un comando del manifiesto que apunte a un servidor instalado en el sistema difiere de la regla actual de los proveedores (el programa debe estar en la carpeta).

### Orden
T1 es la más chica porque el cargador de gramáticas ya existe. T2 y T3 son independientes entre sí. Las que ejecutan programas van al final, T5 antes que T4: un linter corre una vez y termina, así que define los diagnósticos y el permiso antes de sumar un servidor que queda vivo. T6 cierra: migra cuando el formato ya cubre iconos, paletas, coloreado, linters y LSP, y exige extender el manifiesto de proveedores (hoy solo `tests` y `properties`).

## Log
- L1: 2026-12-22, «documenta en odd dar soporte a extensiones para poder integrar con testes o teoremas (creo que ya esta documentado) y para poder tener iconos a determinados formatos de archivo, paletas de colores y colorear o tener LSP de lenguajes»
- L2: 2026-12-22, comprobado: tests y teoremas ya están en workflow-extensions; este documento cubre el resto. No se implementó nada.
- L3: 2026-12-22, «Tmb quiero integracion con linters». Se agregan S5 y T5.
- L4: 2026-12-22, «De hecho quiero que cuando esto se implemente, el soporte que ya existe a determinadas cosas, se migre al formato de extension como si fuera una extension estandar o nativa». Se agregan S6 y T6.
- L5: 2026-12-22, «vamos con @odd/tasks/editor-extensions.md». T1: el adaptador ya resolvía cualquier extensión; faltaban los archivos reconocidos por nombre. El puerto recibe el nombre del archivo y prueba nombre completo y luego sufijo. RED: `an_installed_grammar_colors_any_language_by_suffix_or_whole_file_name`; GREEN: `make ci`. No visto en la ventana. Sigue T2.
- L6: 2026-12-22, revisión nativa de T1 aprobada (lente reliability, consentida). Tres avisos no bloqueantes corregidos en 0af49d3: sesiones por gramática y no por nombre visible (RED observado), orden nombre/sufijo fijado con test, sufijo conservado en nombres no UTF-8. `make ci` pasa.
- L7: 2026-12-22, «Dale». T2 en 43893f8: `icons.json` mapea nombre completo o sufijo a un SVG o PNG (64 KiB, PNG hasta 512 px); dominio `icons`, adaptador `icons`, `file_icon` usa el icono con la marca integrada como respaldo. `make ci` pasa. No visto en la ventana.
- L8: 2026-12-22, «dale, probé los iconos y se ven bien, seguí con T3». T2 verificado por el usuario. T3: 90b68a7 (roles, sin cambio visible) y b1f7209 (`palettes.json`, selector en Configuración, preferencia `palette`; lo elegido a mano queda encima; los colores de estado se ajustan si no se ven). `make ci` pasa. No visto en la ventana.
- L9: 2026-12-22, «se ve bien, seguí con T5». Un linter es un proveedor instalable con `"category": "linter"` (misma instalación, huella y permiso; el programa está en la carpeta y puede llamar herramientas del sistema). Dominio `diagnostic`, puerto `lint` para reutilizar en T4. c99cc56 (ejecución) y 2aed62c (interfaz). `make ci` pasa en un worktree limpio con solo estos cambios; Flint no está disponible en ese worktree. Verificación independiente: S5 pasa, sin bloqueantes. Notas pendientes: al abrir otro workspace la pasada se cancela antes del cambio; el permiso mostrado no se actualiza sin un archivo abierto (igual que los proveedores); un archivo cambiado en disco bajo un borrador intacto puede desfasar líneas; sin test de UI para revocar o cambiar de workspace durante una pasada. No visto en la ventana.
- L10: 2026-12-22, «las extensiones van a poder instalar un LSP, cierto?»: sí, es T4, pendiente.
- L11: 2026-12-22, revisión nativa de T5 aprobada (risk, resilience, reliability; rango 6498569..2aed62c; el rango con T2 y T3 excedía el presupuesto). Corregido: una pasada cancelada ya no lanza el siguiente linter (RED observado). Notas sin corregir: el error de un linter muestra solo los primeros 200 caracteres de stderr y no el código de salida; la lista dibuja todos los hallazgos sin virtualizar; sin test de que una pasada vieja no pise a una nueva.
- L12: 2026-12-22, «dale, arrancá con T4». Un servidor es un proveedor `"category": "lsp"` con `"language"`; diagnósticos, hover e ir a la definición (F12, Ctrl+clic). f129002, 6cbd8b9. Verificación independiente: bloqueante (los servidores sobrevivían al cerrar la ventana), corregido en 20c699a y confirmado con `ps`. `bash ci/quality.sh` pasa (964 tests, 7 ignorados); sin pasada de Flint. Probado con clangd; rust-analyzer no está instalado. No visto en la ventana. Límites: avisos viejos quedan hasta que el servidor republica; un proceso que sale del grupo, o una señal que mata la app, dejan procesos vivos; un `didClose` perdido no se reintenta.
- L13: 2026-12-22, revisión nativa de T4 aprobada (risk, resilience, reliability). Un crítico corregido en d7ad5b1: con dos servidores para el mismo archivo, uno caído apagaba los avisos del sano (RED observado). `bash ci/quality.sh` pasa.
- L14: 2026-12-22, «dale, seguí con T6». Seis manifiestos en `extensions/native/`, leídos por el mismo parser y visibles en Configuración; todo sigue compilado y se comporta igual, así que las carpetas `extensions` y `providers` conviven sin cambios. Verificación independiente: bloqueante (un proveedor de terceros con id `rust`, `monochrome` o `aeneas-lean` se mostraba como nativo), corregido sin reservar ids, para no romper instalaciones. Notas sin cambiar: el manifiesto solo nombra (la detección sigue en el código); el coloreado de Lean no se declara aparte; no se agregó test de códigos de salida de la CLI (el verificador comparó 36 casos contra la versión anterior, iguales).
