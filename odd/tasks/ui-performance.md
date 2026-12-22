# Pr00fview — rendimiento de la UI
Implementado y mergeado en `master` (ramas `perf/ui-performance` y `perf/linear-scan-link`). Plan cerrado: verificación visual de T4 y T5 confirmada por el usuario. Medir primero; el orden de las tareas es tentativo.

## Specs
- S1: «Me da la sensacion de que el programa rinde mal, lee el codigo e investiga por optimizaciones de la UI o posibles calculos innecesarios.»
- S2: «documenta en odd todas esas optimizaciones» — registrar los hallazgos, las alternativas y cómo validarlas. No autoriza implementar el plan.

## Tasks
- [x] T1 (S1, S2) Establecer una referencia reproducible de rendimiento · inline · 586ebbb (ver L10)
- [x] T2 (S1, S2) Separar las notificaciones del editor y de la vista principal · inline · 768866c
- [x] T3 (S1, S2) Reutilizar estados, cobertura, contadores y evidencia visible · inline · 768866c (ver L10)
- [x] T4 (S1, S2) Virtualizar el visor Rust y los grupos Lean · worker · 0b25955 (ver L9, L10, L13)
- [x] T5 (S1, S2) Limitar la preparación y el dibujo del editor a las líneas visibles · inline · b9c8efd (ver L7, L13)
- [x] T6 (S1, S2) Indexar veredictos por nombre exacto · inline · b7cb9c7
- [x] T7 (S1, S2) Evitar recorridos repetidos del buffer · inline · c838d28 (ver L10)
- [-] T8 (S1, S2) Reducir copias y memoria retenida por archivo · no implementada (ver L10)

## Hallazgos y criterios de aceptación

### T1 — Medir antes y después de cada cambio

Comparar en la misma máquina, con el mismo compilador, perfil optimizado, ventana, fuente y datos. Registrar revisión, toolchain, tamaño de entrada, repeticiones y resultados. Usar archivos descartables y evidencia simulada; separar apertura en frío de interacción con el archivo ya cargado.

- Variar por separado líneas (por ejemplo, 100 y 10.000), archivos analizados, contratos y veredictos. Comparar con y sin barra lateral, con el borrador intacto y con cambios sin guardar.
- Repetir escritura, movimiento del cursor, selección, desplazamiento y salto Rust ↔ Lean. Registrar latencia de entrada a presentación y tiempo por cuadro (mediana y p95), memoria residente y asignaciones. Distinguir tiempo de CPU de latencia de presentación si solo se puede medir el primero.
- Contar renders de `ReviewView`, llamadas a `review_states`, filas construidas y llamadas a `shape_line` por interacción. No asumir que cada notificación genera un cuadro ni que GPUI recalcula cada glifo.
- Ejecutar `cargo bench --locked -p verify-core --bench contracts` antes y después como control de parsing y enlace. No mide la UI. Medir `review_states` y el buffer por separado. Validar comportamiento con `make test` y `make ci` antes de entregar cambios de código.

### T2 — Evitar que navegar invalide la revisión

[`Editor::apply`](../../crates/app/src/ui/editor.rs) notifica incluso al mover el cursor. El observador de [`ReviewView`](../../crates/app/src/ui/mod.rs) propaga la notificación sin distinguir el motivo.

Mantener cursor, selección y desplazamiento en el editor. Notificar al padre cuando cambie un dato que muestra, como la cantidad de líneas o el estado del borrador. Comprobar que mover el cursor no recalcula contratos y que escribir, deshacer, rehacer y guardar actualizan encabezado y evidencia cuando corresponde.

### T3 — Calcular estados cuando cambian sus entradas

En [`ReviewView::render`, `row_coverage` y `Evidence::visible`](../../crates/app/src/ui/mod.rs), la vista calcula estados para el archivo activo y la barra lateral vuelve a calcularlos por cada archivo analizado, incluido el activo. Cuando la evidencia no está vigente, se clonan los veredictos para cambiar su presentación.

Reutilizar los estados activos, guardar cobertura por archivo y derivar los contadores del pie de esos resultados. Reutilizar la presentación de evidencia mientras no cambien los veredictos ni el motivo de invalidez. No mutar el resultado original.

Validar cambios de workspace, archivo, revisión, borrador, guardado, recarga fallida y nueva verificación. Un cambio de entradas o toolchain no debe mostrar evidencia anterior como vigente. Conservar diagnósticos y axiomas. No sustituir la comprobación de vigencia al abrir por una entrada de caché.

### T4 — Construir solo filas visibles en los visores

[`read_only_source` y `lean`](../../crates/app/src/ui/panes.rs) construyen todas las líneas Rust y todos los grupos de funciones y contratos Lean. Evaluar `uniform_list` para filas de altura fija y una lista de altura variable para grupos Lean y texto que ocupa varias líneas.

Mantener un índice de línea a función para poder empezar en mitad del archivo. Verificar marcadores, colores, selección y saltos en ambos sentidos, también al redimensionar. Con la misma ventana, las filas construidas deben depender del área visible y un margen, no del total del archivo.

### T5 — Preparar texto visible en el editor

[`EditorElement::prepaint` y `paint`](../../crates/app/src/ui/editor.rs) recorren el documento entero. Se copia cada línea a un `String`, se llama a `shape_line` y se recorren los resultados para selección, cursor y dibujo.

Conservar la altura total para el scroll, calcular el rango visible y preparar solo ese rango más un margen. Reutilizar líneas intactas con una caché acotada que contemple texto, tipografía, estilo y composición IME. Mantener offsets globales aunque la primera fila visible no sea la primera del archivo.

Validar selección fuera de pantalla, clic tras desplazamiento, cursor, Unicode, IME, última línea vacía y cambios de fuente. Contar llamadas a `shape_line` al navegar sin editar.

### T6 — Evitar una búsqueda completa por contrato

[`review_states`](../../crates/core/src/application/standing.rs) filtra los veredictos por cada teorema. Para C contratos y V veredictos, el peor caso es O(C × V). Evaluar un `HashMap` de la biblioteca estándar compartido por las consultas del mismo conjunto: O(V + C) esperado para construir el índice y consultar C contratos, sin contar el costo de las cadenas.

Distinguir ausencia, coincidencia única y duplicados. Dos veredictos para el mismo nombre deben seguir produciendo `Failed` con `several verdicts for this theorem`, nunca elegir el último. Comparar estados y diagnósticos con la referencia, incluidos nombres parecidos y evidencia desactualizada.

### T7 — Indexar el buffer sin cambiar la edición

[`line_count`, `line_col`, `offset_at` y `modified`](../../crates/core/src/domain/buffer.rs) pueden recorrer el texto repetidamente. Las conversiones UTF-16 del [editor](../../crates/app/src/ui/editor.rs) también recorren texto.

Evaluar un índice incremental de comienzos de línea y reutilizar el resultado de `modified` hasta que cambie el texto o la versión persistida. Una bandera que solo se activa al escribir no alcanza: deshacer o volver a escribir el contenido guardado debe dejar el borrador limpio. Considerar un Rope solo si las mediciones lo justifican.

Comparar navegación al inicio y al final, ediciones multilínea, pegado, undo/redo y conversiones entre bytes y UTF-16 con caracteres no ASCII. Mantener el dominio sin dependencias.

### T8 — Reducir copias y retención de memoria

[`show_review` y `analyse_unopened`](../../crates/app/src/ui/mod.rs) duplican la revisión activa o retienen revisiones completas para la lista lateral. [`colored` y `theorem`](../../crates/app/src/ui/panes.rs) clonan estilos y texto de contratos. El texto Rust de solo lectura ya usa `SharedString` por línea; no duplicar ese trabajo.

Evaluar compartir la revisión activa, conservar solo los datos necesarios para recalcular cobertura de archivos inactivos y reutilizar texto y estilos compatibles con GPUI. Medir también las copias del historial de edición antes de considerar cambios; no recortar la capacidad de deshacer como efecto secundario.

Comparar asignaciones y memoria retenida al abrir varios archivos, analizar el workspace y cambiar de raíz. Verificar que la cobertura se actualice tras nuevos veredictos y que alternar colores no altere el contenido.

## Log
- L1: Me da la sensacion de que el programa rinde mal, lee el codigo e investiga por optimizaciones de la UI o posibles calculos innecesarios.
- L2: documenta en odd todas esas optimizaciones
- L3: Investigación estática y plan documentados. T1–T8 son trabajo futuro; no se ejecutó un perfilador ni se cuantificaron mejoras.
- L4: «Arranquemos con la implementacion de @odd/tasks/ui-performance.md». Se implementó en este orden: T1 (parcial), T6, T7, T2, T3 (parcial). T4, T5, T8 siguen pendientes.
- L5: Mediciones (`cargo bench --locked -p pr00fview-core --bench ui_model`, rustc 1.99.1, misma máquina, release). `review_states` con 512 contratos: 614 µs → 33 µs (128: 33,5 → 7,7 µs). `Buffer` con 10.000 líneas, cursor al final: `line_count` 75 µs → 1 ns, `line_col` 72 µs → 19 ns, `modified` 2,9 µs → 1 ns, `move_up`+`move_down` 385 µs → 76 ns. Son tiempos de CPU del modelo puro; no miden GPUI. T2 y la parte activa de T3 se validan con un test de eventos y la suite, sin medir cuadros todavía.
- L6: Límite de rebanada (~400 líneas) alcanzado tras T2/T3; el siguiente trabajo (T4, T5) es de GPUI y conviene en otra rebanada.
- L7: T5: `EditorElement::prepaint` prepara solo las filas del viewport (`content_mask`) más 4 de margen (`visible_rows`, con test); `Laid` guarda `first_row` y clic, IME y selección usan filas absolutas. `Buffer` expone `line_range` y `line_of`. NO verificado: no se pudo abrir la ventana con la herramienta de pantalla; falta probar a mano desplazamiento, clic tras scroll, selección fuera de pantalla, IME y última línea vacía. No se añadió caché de líneas: GPUI ya cachea el layout de texto; medir antes de duplicarlo. Tampoco hay contador de `shape_line` (T1 sigue parcial).
- L8: Referencia de carga (`cargo bench --locked -p verify-core --bench contracts`, release, rustc 1.99.1). `rust_parse`: 64 fn 66 µs, 512 fn 2,9 ms, 2.048 fn 45,7 ms (4× funciones → 15,6× tiempo: superlineal, probablemente `src[..end].matches('\n')` por función en `scan`). `link`: 1,6 ms → 25,6 ms (16×). Extrapolado a 5.000 funciones serían del orden de cientos de ms de carga, no 1 fps: el cuadro lento es el render del visor (T4). Candidato nuevo, no planificado: hacer lineal `scan` y `link`; requiere autorización de alcance (crate adapters/core).
- L9: T4: el visor Rust usa `uniform_list` (filas de 23 px, mapa línea→función `function_at` construido en `show_review`) y los grupos Lean `list` + `ListState` (overdraw 300 px, sin afinar). Cambios de comportamiento: las líneas Rust largas se recortan en vez de envolverse; el relleno de 16 px queda fuera de la lista; si dos funciones empiezan en la misma línea gana la primera. `make ci` y 27 tests pasan. NO verificado: scroll, saltos Rust↔Lean (4 líneas de margen), hover/clic, marcadores, redimensionado, estados vacíos, ni filas por cuadro / fps con 5.000 funciones.
- L10: Cierre del plan por evidencia. Medido en release con 5.000 funciones y 1.000 contratos: durante el scroll la vista hace 26–46 renders/s y construir su árbol tarda 0,25 ms de media (0,75 ms máx.), incluido `review_states`; CPU 18–29 % de un núcleo y memoria estable (~144 MB). Con un archivo de 100 funciones el consumo es igual (CPU 26–27 %, GPU 42–45 %), así que ya no depende del tamaño del archivo; en reposo 0 %. El usuario confirmó que la app corre en las GPU integradas y que rinde bien. Por eso no se implementan: resto de T3 (caché de cobertura por archivo y de evidencia visible; el coste medido es < 1 % del cuadro), conversiones UTF-16 de T7 (0,28 ms por llamada con 240 KB, 1–1,5 ms por tecla en el peor caso) y T8 (memoria 144 MB sin crecer al hacer scroll; no se midió por archivo abierto). T1 se da por cumplido con los benchmarks `ui_model` y `contracts` más estas mediciones manuales; no se añadieron contadores de `shape_line`. Reabrir cualquiera si una medición futura lo justifica. Sigue abierta la verificación visual de T4/T5 por el usuario y el candidato no planificado: `scan` y `link` superlineales (L8).
- L11: `scan` y `link` lineales (rama `perf/linear-scan-link`). `scan` ya no cuenta saltos de línea desde el inicio por cada función (`end_line = i + 1 + saltos del extent`); `link` parte cada enunciado en corridas maximales de caracteres de identificador (una aparición como palabra completa es exactamente una corrida) y resuelve cada función con un `HashMap`; un nombre con caracteres fuera de ese conjunto conserva la búsqueda directa. Tests de equivalencia contra la definición (prefijos `f`/`f1`/`f10`, continuación con `.`, pegado, comillas, Unicode, repetidos, nombres duplicados, módulo no tokenizable) y de `end_line` (multilínea, CRLF, declaración sin cuerpo) pasaron antes y después del cambio. Medición (`contracts`, release, rustc 1.99.1): `rust_parse` 2.048 fn 45,7 ms → 0,57 ms (512 fn 2,9 ms → 0,14 ms); `link` 2.048 fn 25,6 ms → 0,48 ms (512 fn 1,6 ms → 0,10 ms).
- L12: Verificación visual parcial por el usuario (release, 5.000 funciones, 1.000 contratos): scroll fluido, marcadores y función activa correctos en ambos paneles. Las funciones sin teorema muestran «Sin contrato» (fixture con 1.000 contratos, no un fallo). «Verificar» queda deshabilitado en modo archivos por diseño: «Verificación no disponible: sin workspace». Pendiente de comprobar: saltos Rust↔Lean, redimensionado, estados vacíos y el editor (T5) sobre el archivo grande.
- L13: El usuario verificó a mano T4 y T5 (saltos, redimensionado, estados vacíos y editor sobre el archivo grande) y confirmó que todo se ve bien. T1–T7 cerradas; T8 y el resto de T3/T7 descartadas por medición (L10).
