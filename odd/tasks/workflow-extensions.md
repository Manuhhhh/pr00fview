# Pr00fview · Extensiones de revisión
Propuesta para ampliar el [MVP](pr00fview-mvp.md). El primer proyecto nuevo será
TypeScript con Vitest y TLA-ts. Primero se integrarán las extensiones en Pr00fview.
Después se podrán instalar por separado.

Este panel comparte la ventana con las [terminales persistentes](persistent-terminals.md).
Al seleccionar una terminal se ocultan el editor y el panel. Al volver al código
se restaura la disposición de revisión sin perder el borrador ni los filtros.

## Specs
Texto citado literalmente de esta propuesta, que el usuario confirma como expresión de lo que quiere implementar (ver L1).
- S1: "Al revisar una función, quiero ver qué casos la ejercitan, qué propiedades se verifican y qué evidencia existe para la versión que estoy leyendo."
- S2: "Quiero llegar desde el código a la declaración y volver sin perder el contexto."
- S3: "**Automática** usa señales de archivos y manifiestos, **Activada** permite indicar archivos fuera de las convenciones y **Desactivada** tiene prioridad." (preferencia local por proyecto en Configuración → Extensiones)
- S4: "Con cero categorías activas queda el editor. Con una se muestra directamente su lista. Con varias aparecen pestañas **Tests**, **Propiedades** y **Teoremas** según corresponda."
- S5: "Mantener los atajos 1/2/3 para código, ambos y panel. Mantener las acciones específicas de Lean, incluidos resumen, comparación de enunciados y aceptación de la base."
- S6: "Un resultado global jamás se reparte entre las filas."
- S7: "Solo el evaluador de evidencia Lean puede otorgar `Proved`."
- S8: "La ejecución requiere una acción explícita sobre un proyecto de confianza."
- S9: "Ante un borrador modificado o entradas cambiadas mostrar el resultado anterior como desactualizado."

## Tasks
Detalle y criterios de cierre en «Etapas y criterios de cierre». Ruta: parent inline salvo disparador de writer.
- [x] T0 (S1, S6): validar Vitest y TLA-ts con muestras reales. Route: inline. Commit: ver Log L3 (hallazgos en «Resultados de T0»).
- [x] T1 (S4, S5, S7): panel común con proveedores simulados y Lean adaptado. Route: inline + writer por corte. Commits: f22cb63 (núcleo), 92794ea, 8ae4a01, f779633, 3b53280 (app). `make ci` verde.
- [x] T2 (S1-S4): activación por proyecto, descubrimiento de Vitest y TLA-ts, lectura parcial. Route: inline + writers (cortes en paralelo con superficies disjuntas). Commits: 4c7497e, 6622600, 865b5d9, a30cba2, 1f552c6 y la prueba de aceptación (L13). `make ci` verde.
- [x] T3 (S6, S8, S9; reabierta por L23, cerrada en L24): ejecutar y explicar, Vitest y luego TLA-ts. Route: writers + independent verification. Commits: hasta 52f0180, ecf569c y 98635d3. `make ci` verde.
- [x] T4 (S2, S7): Lean nativo como integración independiente. Route: inline. Commit: ver L25.
- [x] T5: extensiones instalables, manifiesto y protocolo por stdio. Route: inline. Commit: db71d4a (L26). Sin constancia de la verificación independiente ni de la revisión. Alto riesgo (ítems 2 y 3): commit propio.

## Diseño

## Qué debería poder hacer

Al revisar una función, quiero ver qué casos la ejercitan, qué propiedades se
verifican y qué evidencia existe para la versión que estoy leyendo. Quiero
llegar desde el código a la declaración y volver sin perder el contexto.

Ejemplo de aceptación con tres archivos guardados y resultados ilustrativos

```text
src/counter.ts                 │ [ Tests 1 ]   Propiedades 1      ⚙
                              │ Solo este archivo  ✓     Buscar…
export function increment() { │
  count += 1                  │ Vitest · counter.test.ts
}                             │ ✓ incrementa de 0 a 1
                              │   Abrir test       Ejecutar archivo
```

Al elegir «Propiedades», el editor conserva el archivo, el cursor y el borrador.

```text
src/counter.ts                 │   Tests 1   [ Propiedades 1 ]    ⚙
                              │ Solo este archivo  ✓     Buscar…
export function increment() { │
  count += 1                  │ TLA-ts · counter.tla.ts · modelo separado
}                             │ × count < 3   ·   Contraejemplo
                              │   0 → 1 → 2 → 3    Ver pasos
                              │   Abrir modelo     Comprobar modelo
```

El test comprueba una llamada. La propiedad falla tras tres llamadas en el modelo.
Si el modelo está separado, hay que mostrarlo incluso cuando se haya asociado
explícitamente al código. La asociación por sí sola no demuestra equivalencia.

## Comportamiento del panel

- En **Configuración → Extensiones** cada integración tiene una preferencia local
  por proyecto. **Automática** usa señales de archivos y manifiestos, **Activada**
  permite indicar archivos fuera de las convenciones y **Desactivada** tiene prioridad.
  Mostrar la razón de la detección y si falta una herramienta para ejecutar.
- Con cero categorías activas queda el editor. Con una se muestra directamente
  su lista. Con varias aparecen pestañas **Tests**, **Propiedades** y **Teoremas**
  según corresponda. Dos librerías de tests comparten pestaña y se distinguen por
  proveedor. Los números cuentan declaraciones en el alcance elegido.
- Mantener la pestaña elegida al cambiar de archivo. Si queda vacía, ofrecer
  «Ver todo el proyecto». Conservar la búsqueda y la selección por pestaña.
  Recordar la última pestaña por proyecto mientras siga disponible.
- **Solo este archivo** incluye declaraciones locales y relaciones conocidas con
  el archivo abierto. **Proyecto** incluye también declaraciones sin vínculo.
  La primera vista usa el archivo, candidatos directos y el índice disponible.
  Evitar recorrer el proyecto completo en cada apertura.
- Distinguir **declarado aquí**, **vínculo explícito**, **posible relación** y
  **sin vínculo**. El mismo nombre de archivo sugiere una relación. Mostrarla
  aparte y permitir confirmarla localmente. Saltar automáticamente a la definición
  solo con un vínculo inequívoco. Admitir varios archivos por test y viceversa.
- Mantener los atajos 1/2/3 para código, ambos y panel. Mantener las acciones
  específicas de Lean, incluidos resumen, comparación de enunciados y aceptación
  de la base. No mezclar sus contadores con los de tests.

## Qué aporta cada extensión

| Integración | Detección y lectura inicial | Acción y evidencia |
| --- | --- | --- |
| Rust + Aeneas + Lean | Conservar los contratos enlazados actuales | Mantener Verificar, diagnósticos, política de axiomas y vigencia |
| Vitest | Señal de Vitest en el paquete o configuración. Leer casos literales de `test` e `it` y grupos `describe` en `*.test.ts` y `*.spec.ts` | Ejecutar el archivo de tests. Mostrar pasó, falló, omitido o pendiente por caso |
| TLA-ts | Detectar `*.tla.ts` y permitir elegir un `.ts` como modelo. Identificar las propiedades admitidas por la versión elegida | Comprobar el modelo. Mostrar contraejemplo con pasos, exploración completa dentro de los límites o resultado inconcluso |
| Lean nativo | Reutilizar el catálogo de teoremas y lemas de `.lean`, incluso sin Rust | Primero navegar. Añadir verificación por declaración cuando haya evidencia suficiente |

Conservar un único registro por declaración Lean aunque aparezca en el catálogo
y como contrato. Aeneas aporta el enlace y la evidencia específicos. Detectar
Vitest por paquete en un monorepo. Un archivo TypeScript común no activa TLA-ts.

## Contrato interno propuesto

El panel agrupa por tipo de contenido. El proveedor conoce el formato y las
acciones. Por ejemplo, se podría incorporar otra librería de tests sin añadir
una pestaña ni cambiar el editor.

| Operación | Responsabilidad |
| --- | --- |
| `detect` | Recibir el inventario y señales de configuración. Devolver raíces aplicables, motivo y capacidades disponibles |
| `discover` | Recibir el alcance y textos guardados. Devolver declaraciones, ubicaciones, vínculos y avisos de lectura parcial |
| `run` opcional | Recibir una selección explícita y su alcance real (archivo, modelo o proyecto). Entregar resultados identificables y diagnósticos |

Cada declaración tiene una identidad compuesta por proveedor, raíz de paquete,
ruta relativa y clave local (p. ej. suite y caso). La línea sirve para navegar.
Ante nombres duplicados sin identificación fiable, conservar las filas y dejar
el resultado sin asignar. Un resultado global jamás se reparte entre las filas.

Separar el descubrimiento, el resultado original, su vigencia y la revisión
humana, como propone el [ADR 0003](../../docs/adr/0003-evidence-and-review.md).
Conservar evidencia específica de cada flujo. Solo el evaluador de evidencia
Lean puede otorgar `Proved`. Una salida exitosa sin datos válidos, un tiempo
agotado o un informe incompleto deben dejar visible qué falta comprobar.

### Lean nativo: alcance de ejecución y evidencia

Hoy la integración solo lee y navega: no ejecuta nada ni muestra veredictos. Las
reglas siguientes son una propuesta para cuando se agregue verificación:

- **Alcance.** Acción explícita sobre un proyecto de confianza, por módulo
  (archivo), con la herramienta local del proyecto y sin descargas. El resultado
  del módulo no se reparte entre declaraciones (S6).
- **Evidencia.** Solo el evaluador de evidencia Lean otorga `Proved` (S7), por
  declaración y con diagnósticos y política de axiomas. Una salida exitosa sola
  no alcanza, `sorry` queda como `HasSorry` y un cambio de entradas deja el
  resultado desactualizado, como en el [ADR 0003](../../docs/adr/0003-evidence-and-review.md).

### Distribución en el código actual

- **`crates/core`**. Agregar tipos de catálogo y relaciones en `domain/`, puertos
  de lectura y ejecución independientes en `ports/` y coordinación en
  `application/`. Mantener el núcleo sin dependencias. Conservar `Target` y
  `Review` para el flujo Rust/Lean y adaptar sus datos. Un proyecto TypeScript
  debe abrirse sin construir un `Target` Rust ficticio.
- **`crates/adapters`**. Implementar los analizadores, preferencias locales y
  ejecución de cada herramienta en módulos. Mantener las rutas públicas de
  `verify-core` y separar las [extensiones de coloreado](syntax-highlight.md).
- **`crates/app`**. Registrar proveedores en `main.rs`. En `ui/catalog.rs`,
  `ui/mod.rs` y `ui/panes.rs` generalizar la selección de vista, el filtro y la
  disponibilidad que hoy dependen de `has_theorems`. Conservar los detalles
  especializados de Lean. La interfaz recibe datos y acciones disponibles.

## Etapas y criterios de cierre

- **T0 · Validar las herramientas.** Preparar un proyecto mínimo propio con
  los tres archivos del ejemplo. Fijar versiones para la prueba. Guardar muestras
  de éxito, fallo, ejecución parcial y error de herramienta. Verificar qué
  identificadores, ubicaciones, límites y pasos expone cada una. Si falta
  atribución por propiedad, presentar el resultado a nivel de modelo.
- **T1 · Panel común.** Probar primero con proveedores simulados y adaptar
  Lean. Verificar cero, una y varias categorías, cambios de pestaña con borrador,
  búsqueda, navegación y una extensión que falla sin ocultar las demás. Preservar
  la CLI, el catálogo Lean sin Rust y la revisión Aeneas existente.
- **T2 · Primer corte usable en TypeScript.** Integrar activación por proyecto
  y descubrimiento de Vitest y TLA-ts. Al abrir el ejemplo sin Node instalado
  se puede alternar, buscar y abrir las declaraciones compatibles. Marcar casos
  dinámicos o sintaxis no soportada como lectura parcial. Desactivar Vitest deja
  solo Propiedades. Reabrir respeta la preferencia.
- **T3 · Ejecutar y explicar.** Primero Vitest, después TLA-ts. Reproducir el
  ejemplo con resultados reales en un proyecto de confianza. Probar además
  duplicados, salida malformada, cancelación, cambio de herramienta y respuestas
  tardías al cambiar de proyecto. Aquí termina el primer MVP con ejecución.
- **T4 · Lean nativo.** Exponerlo como integración independiente con el
  lector existente. Validar proyectos Lean puros y mixtos sin duplicar filas.
  Definir por separado el alcance de ejecución y las reglas de evidencia.
- **T5 · Extensiones instalables.** Publicar un manifiesto versionado, un
  protocolo de mensajes por entrada y salida estándar y un ejemplo de proveedor.
  Probar que una librería de tests adicional se instala, activa, falla y se
  desactiva sin recompilar Pr00fview. Tratar instalación, compatibilidad y permiso
  de ejecución por separado. Un proceso externo también tiene acceso al sistema.

### Resultados de T0

Muestras en `crates/adapters/tests/fixtures/typescript-t0/` (`project/` con versiones
fijas y `captured/` con salidas reales, rutas normalizadas). Versiones: vitest 5.1.2,
tla-ts 0.0.24, typescript 7.1.2, Node 26.15.1.

**Vitest**
- `vitest list --json` da `name` («suite > caso»), `file` y `location` (línea y columna),
  pero **omite `skip` y `todo`** y devuelve los casos dinámicos con el texto literal de la
  plantilla (`dinamico ${n}`). Un archivo con error de sintaxis sale con código 1, sin salida JSON y el error en stderr.
  La lectura propia de Pr00fview debe cubrir `skip`/`todo` y marcar lo dinámico como parcial.
- `run --reporter=json --outputFile` da por caso `ancestorTitles`, `title`, `fullName`,
  `status` (`passed`, `failed`, `skipped`, `todo`) y `failureMessages`, **sin ubicación**.
  Código de salida 1 si algo falla. Con `-t` sin coincidencias sale 0 y sin casos.
- Duplicados: `igual`/`igual` llegan como dos entradas con el mismo `fullName`; solo el orden
  las distingue. Según la spec, quedan sin asignar. Los dinámicos corren como `dinamico 1`,
  `dinamico 2` y no casan con la declaración leída.
- Un error de archivo (sintaxis) aparece como `status: failed`, `assertionResults: []` y un
  `message`: es un resultado del archivo, no de un caso.
- Ejecutar un archivo concreto limita `testResults` a ese archivo (resultado parcial).

**TLA-ts**
- Sin salida estructurada: texto de TLC. Estados por código de salida: `0` sin error,
  `12` invariante violado, `75` inconcluso (modelo sin fin; el mensaje dice que comprobó
  hasta 20 pasos), `255` error de herramienta o de TypeScript (`TlaTypeScriptError`).
- Violación: `Error: Invariant <nombre> is violated.` seguido de `State N:` con el valor de
  cada variable y la acción (`<increment line …>`). Es la traza para «Ver pasos».
- **Solo se informa la primera propiedad violada** (con `small`, `positive` y `tiny` salió
  solo `tiny`): las demás quedan sin comprobar. Hay que mostrarlas así, no como pasadas.
  Sin atribución fiable por propiedad cuando pasa: «sin error» es a nivel de modelo.
- Efecto lateral: al fallar escribe `Program_TTrace_<n>.tla` (y `.bin`) junto al modelo.
  T3 debe ejecutar en un directorio controlado o limpiar esos archivos y no tratarlos como
  parte del proyecto.
- No hay `--help` (se interpreta como opción de TLC). Las propiedades son las `export const`
  que devuelven booleano.

## Ejecución y validación

Abrir, guardar y cambiar de pestaña solo usan lectores internos. La ejecución
requiere una acción explícita sobre un proyecto de confianza. Mostrar herramienta
y alcance, usar la versión local y evitar descargas automáticas. Ejecutar fuera
del hilo GPUI con cancelación y límite de tiempo. Ignorar respuestas de sesiones
o proveedores desactivados. Conservar la exclusión entre guardado y ejecución.

Asociar cada corrida a sus entradas, configuración, proveedor y herramientas.
Ante un borrador modificado o entradas cambiadas mostrar el resultado anterior
como desactualizado. Si no se pueden identificar las dependencias, evitar
reutilizar el resultado como vigente. Empezar sin caché persistente para los
flujos nuevos.

Usar dobles y muestras locales en las pruebas habituales. Reservar las pruebas
con procesos reales para proyectos explícitamente autorizados. Probar los
adaptadores por su API pública, ejecutar la suite enfocada con Flint y cerrar
cada entrega con `make ci`.

### Referencias para T0

- [Vitest CLI](https://vitest.dev/guide/cli.html#vitest-list) documenta el
  listado y sus diferencias entre versiones. Para ejecutar, contrastar los
  resultados con el [informe JSON](https://vitest.dev/guide/reporters.html#json-reporter)
  de la corrida actual en un archivo nuevo.
- [TLA-ts](https://github.com/aidenybai/tla-ts#cli) distingue la comprobación
  de modelos TypeScript y la demostración de módulos TLA+. La primera entrega
  cubre la comprobación de modelos. El formato de los resultados y el detalle
  de las trazas quedan por validar en T0.

## Log
- L1: 2026-12-21, el usuario confirmó que no hace falta registrar su petición original: esta propuesta ya expresa lo que quiere implementar. Sus frases son la fuente de las Specs.
- L2: 2026-12-21, el usuario pidió revisar ODD y eligió convertir esta propuesta en documento ODD completo («Vamos con 4», opción «workflow-extensions»). Se añadieron Specs, Tasks y Log; el texto de diseño no cambió.
- L3: 2026-12-21, T0 completada inline en la rama `feat/workflow-extensions`: muestras reales guardadas como fixtures; hallazgos en «Resultados de T0».
- L4: 2026-12-21, T1 corte A: tipos, puerto `Provider`, `gather` con aislamiento de fallos, `Layout` (cero/una/varias categorías) y `PanelState` (pestaña, ámbito, búsqueda y selección por pestaña). 11 tests nuevos en `crates/core/tests/panel.rs`, RED observado antes (módulos inexistentes). `make test` y `make lint` verdes.
- L5: 2026-12-21, T1 corte B dividido tras explorar la UI (C1 cableado sin cambio de comportamiento, C2 recolección asíncrona, C3 pestañas y cuerpo de proveedor, C4 búsqueda y ámbito). C1 hecho: `Services.providers`, `PanelState` en `ReviewView`, `panel_layout()` como única puerta de las teclas 1/2/3, el selector de vista y el respaldo de `render`. `has_theorems`, `using_catalog` y `View` intactos. `make lint` y `make test` verdes.
- L6: 2026-12-21, T1 corte B, C2 hecho: `gather` ya no crea categoría para un proveedor que no encuentra nada (sí si declara o falla); `load_panel` recolecta fuera del hilo GPUI y descarta respuestas tardías por época y proyecto. 7 tests nuevos (2 núcleo, 5 app). Pendiente para C3: quitar `#[expect(dead_code)]` de `ReviewView.panel` y decidir si `gathered` del archivo anterior se limpia al abrir otro (hoy se conserva hasta que llega la respuesta).
- L7: 2026-12-21, T1 corte B, C3 hecho: barra de pestañas (Tests/Propiedades/Teoremas con conteos separados), lista de proveedor con etiqueta de relación en texto, avisos de fallo y lectura parcial, pie propio por pestaña. Revisión propia: en una pestaña de proveedor `v`/`a`/`z` actuaban sobre Lean sin verse y las flechas movían la selección de Lean; corregido (`lean_actions_on`, `step_provider_row`) con RED observado. Contrato fijado: `Identity.root` es relativa al workspace y `path` a `root`. El diff pasa de 400 líneas (≈290 son tests); se acepta por ser un único cambio de UI cohesivo. `make lint` y `make test` (444) verdes.
- L8: 2026-12-21, T1 corte B, C4 hecho: búsqueda por pestaña (el mismo campo cambia de texto al cambiar de pestaña; la de Lean intacta en `nav.theorem_query`), ámbito «Solo este archivo»/«Proyecto», «Ver todo el proyecto» solo si añade filas, Enter abre la fila filtrada. El escritor no observó RED; lo compensé con mutación (filtro sin consulta y selección sin acotar hacen fallar tests). 6 tests nuevos; `make lint` y `make test` (450) verdes.
- L9: 2026-12-21, T1 cerrada: `make ci` pasa (`quality: all gates passed`). Fuera de alcance de T1 y a resolver después: acciones Lean con teclas en un proyecto sin pestaña Teoremas, y la reconciliación de los dos ámbitos (`nav.catalog.all` y `PanelState.scope`) queda para T2.
- L10: 2026-12-21, T2 dividida tras mapear ajustes y almacenamiento: (1/2) núcleo, (3) helper de escritura atómica, (4) preferencias por proyecto, (5) Vitest, (6) TLA-ts, (7) Configuración → Extensiones, (8) cableado y `make ci`. Cortes 1/2 hechos: `Provider::detect(&Inventory)` y `discover(&Detection, file, &dyn FileReader)`, `Mode {Auto, On, Off}` con Off por encima de todo (S3), `Declaration.links` y `relation()` pura (un nombre parecido nunca da `Explicit`; `gather` recalcula las relaciones). 12 tests nuevos. Pendiente para la UI: mostrar la razón de la detección (S3). Los tests de app con fakes colocan cada declaración según su relación.
- L11: 2026-12-21, T2 cortes 4-6 hechos por tres escritores en paralelo (superficies disjuntas) y verificados juntos: preferencias por proyecto en `$CONFIG/pr00fview/projects/<sha256 de la raíz>.txt` (6622600), proveedor Vitest con lector literal de casos incl. `skip`/`todo`, duplicados con clave distinta y avisos de lectura parcial (865b5d9), proveedor TLA-ts con propiedades `export const … => <booleano>` y aviso de resultado a nivel de modelo (a30cba2). Revisión propia: la mutación de `is_boolean` siempre-verdadero no la detectaba ningún test; añadido `a_function_that_returns_a_value_is_not_a_property`. Se descartó el helper de escritura atómica compartido (refactor sin spec); `detect` puede leer manifiestos pequeños pero no lanza procesos. `make lint` y `make test` (504) verdes. Quedan los cortes 7 (Configuración → Extensiones) y 8 (cableado y `make ci`).
- L12: 2026-12-21, T2 corte 7 hecho (Configuración → Extensiones): filas por integración con selector Automática/Activada/Desactivada, razón de detección, aviso de herramienta local ausente (solo `node_modules/.bin`, sin PATH ni procesos), archivos manuales en modo Activada, persistencia por proyecto fuera del hilo GPUI, `Off` quita la pestaña al instante y respuestas anteriores al cambio se descartan. También quedó cableado: proveedores registrados en `main.rs`, `load_panel` con inventario real, preferencias y lector. 517 tests verdes. Límites conocidos: las razones de detección solo se conocen tras reunir con un archivo abierto; un cambio de modo vacía un instante las pestañas de los demás proveedores. El corte 7 quedó en ~850 líneas (≈330 tests) por la reanudación tras un error de red del subagente.
- L13: 2026-12-21, T2 cerrada (f5481ce). Prueba de aceptación de punta a punta (`t2_acceptance`, 8 tests) con los proveedores reales y el almacén real de preferencias en directorios temporales: pestañas y conteos por ámbito, avisos de lectura parcial, búsqueda por pestaña, abrir fila en su línea (con borrador modificado pregunta y lo conserva), aviso de herramienta local ausente, Vitest Desactivado deja solo Propiedades y reabrir lo respeta, modelo `.ts` manual solo en modo Activada. No se pudo observar «no se ejecutó nada» en pruebas (se afirma el texto de herramienta ausente y que los lectores no usan procesos). Mutaciones comprobadas: `notice_line` sin avisos y `persist_extension` sin guardar hacen fallar los tests. `make ci`: 525 tests, todas las compuertas pasan. Pendiente declarado: reconciliar `nav.catalog.all` con `PanelState.scope`, razones de detección solo tras reunir con archivo abierto.
- L14: «@odd/tasks/workflow-extensions.md Terminemos de implementar esto». Ejecución real: «Sí, solo el ejemplo de T0», en copia temporal con herramientas locales y sin descargas.
- L15: T0 reproducido en copia temporal con npm offline sin scripts de instalación: Vitest 5.1.2 (passed/skipped/todo), tla 0.0.24 (código 12, small, count 0 → 1 → 2 → 3, archivo Program_TTrace junto al modelo). Esto valida las herramientas, no aún los adaptadores.
- L16: T3 núcleo 5632d08 (5 pruebas); supervisor 1a7aef1 y 79e5cba (9 pruebas). El validador rechazó R4-001 por R4-REG-001: un arranque bloqueado podía ejecutar después de cancelar. Verificación aislada sin pruebas por deriva de lib.rs. Liberación de review-a7bb4b89fe4ca396 confirmada, sin aprobación, con motivo «Liberar el linaje rechazado para corregir R4-REG-001 y someterlo a una nueva revisión». Nuevo corte separado para la regresión.
- L17: Vitest real pasó trusted_t0_vitest en la copia temporal de T0; 13 pruebas con dobles. Seis pruebas GPUI extension_execution verdes tras conectar LocalExecution (las pruebas inyectan dobles).
- L18: Supervisor 27d0af1 y 6f014a1: 11 pruebas, Vitest y TLA-ts reales verdes, make ci verde. El validador confirmó las correcciones de grupo y shell pero rechazó el nuevo linaje review-67750ac6ea68df74 por TV-001 y TV-002. La verificación independiente no ejecutó pruebas por diferencias con lib.rs. Adaptadores y UI aún sin commit. La copia TLA omite node_modules; vigencia desconocida si Node no está fijado.
- L19: Autorizada y confirmada la liberación del segundo linaje rechazado («Liberar el linaje rechazado para corregir TV-001 y TV-002 y someterlo a una nueva revisión»). Corte 754f6ca: verificación independiente en worktree limpio Linux: 14 pruebas y una sonda independiente verdes, tres fallos reproducidos en 6f014a1. Revisión detectó incompatibilidad no probada en macOS al asignar grupos a procesos ya terminados.
- L20: ace009a corrigió la asignación en Darwin. RDD detectó CR-001 (límite de 4096 descriptores). Liberación de review-430be1a7280848df autorizada y confirmada para corregir CR-001. T0 real y make ci verdes tras los cambios TV en Linux. Sin runtime de macOS.
- L21: cb1751e (CR-001) aprobado y consumido por RDD. Sin ejecución Darwin. La copia limpia requiere /home/mnh/Projects/pr00fview/flint: 14 pruebas Linux pasan con esa ruta. Vitest cbf85b0 (1186 líneas, incluidas 476 de pruebas) en revisión separada. El corte de TLA-ts aún no está en el índice.
- L22: Prueba de aceptación T3 de punta a punta (`t3_acceptance_*`, 2 tests): descubrimiento, adaptador `LocalExecution` y atribución reales; solo los dos ejecutables locales son dobles con salida capturada. Confirma antes de ejecutar (0 lanzamientos), Vitest ejecuta el archivo entero, TLA-ts atribuye solo el invariante violado, vigencia no fijada. `make ci` verde. Pendiente T3: revisión separada del corte TLA-ts y cierre; T4 y T5 sin empezar.
- L23: 2026-12-21, «continnuemos». Revisión `review-bb3c82d0605d2974` (cbf85b0..52f0180, tres lentes) aprobada sin hallazgos y confirmada. Verificación independiente: `make ci` y los dos T0 reales verdes, pero cuatro bloqueos TLA-ts con tla 0.0.24: B1 (estimación «based on the actual fingerprints» rechazada) y B2 (violación en el estado inicial sin contraejemplo), corregidos con RED observado y salidas reales capturadas; B3 (un `.env` o un `target/` grande impiden toda ejecución) y B4 (el modelo no puede importar paquetes porque la copia omite `node_modules`) requieren decisión del usuario.
- L24: 2026-12-21, «Vamos con tu recomendacion»: B3 y B4 corregidos en 98635d3 (RED observado). La copia TLA deja fuera secretos, `target` junto a `Cargo.toml` y `dist` junto a `package.json`, y enlaza `node_modules`. T0 real verde en copia temporal con `target/` de 130 MB y un paquete importado; la parte de secretos solo se probó con dobles (una regla de permisos bloqueó crear el archivo). `make ci` verde. Revisión `review-0557371ac7e46f0c` aprobada con avisos no bloqueantes: el README prometía de más sobre rutas relativas (corregido); quedan sin diagnóstico las rutas omitidas (R4-001/002, R3-003). Sin probar: macOS y cancelación con herramientas reales. T3 cerrada: termina el primer MVP con ejecución. Quedan T4 y T5.
- L25: 2026-12-21, «Vamos con t4». Lean aparece en Configuración → Extensiones (id `lean` en las preferencias) con la razón de detección; Desactivada quita el catálogo nativo y Activada suma archivos elegidos a mano. Supuesto: Desactivada no oculta los contratos enlazados, que pertenecen a la integración Rust + Aeneas. Catálogo y contratos siguen siendo vistas excluyentes, así que no se duplican filas. 6 pruebas GPUI; con la regla de Off anulada fallan 3. `make ci` verde. Las reglas de ejecución y evidencia quedan como propuesta en el diseño.
- L26: 2026-12-21, «vamos con t5» y «dale» al permiso por proyecto. Proveedores instalables (manifiesto 1, protocolo 1, JSON por stdio): instalar solo copia, la detección usa sufijos del manifiesto sin lanzar procesos y el programa corre solo con permiso por proyecto ligado a la huella de sus archivos (dos pulsaciones para darlo). Primer corte: solo listar declaraciones; ejecutar tests externos queda fuera. Ejemplo en `extensions/node-test`. 8 pruebas de adaptador y 1 GPUI; `make ci` verde. Pendiente: verificación independiente y revisión.
- L27: 2026-12-24, «sí, actualizá esos cuatro documentos». T5 se marca hecha: está en db71d4a, con `make ci` verde según L26. La verificación independiente y la revisión que L26 dejó pendientes no constan en este documento. Ejecutar tests desde una extensión, fuera de aquel corte, se hizo en la T16 de `windows-support.md`.
