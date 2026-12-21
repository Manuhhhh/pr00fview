# Proofview T7a — detectar que el enunciado de un teorema cambió
Plan, sin implementar. Parent: odd/tasks/proofview-mvp.md T7 (S3). Primera versión: avisar que un enunciado cambió respecto de una base aceptada; no afirma que el teorema se debilitó.

## Specs
- S1: «Teoremas debilitados» — elegido entre diff semántico, teoremas debilitados, ingesta de cambios de agentes y checklist, para planificar primero.
- S2: «Instantánea en .proofview (recomendado)» — la base es una instantánea de enunciados que un adaptador guarda en `.proofview/` y el usuario acepta; no usa git ni el estado aprobado del revisor.
- S3: «Solo "el enunciado cambió" (recomendado)» — compara texto normalizado y marca cambiado, nuevo o desaparecido, sin afirmar que se debilitó. La heurística de debilitamiento y la comprobación con Lean quedan fuera de esta versión.
- S4: «Dimensión aparte (recomendado)» — una insignia propia junto al teorema, separada de Probada/Fallida; no se agrega un valor a `Standing`.
- S5: AGENTS.md: una coincidencia de nombre no es una prueba; evidencia ausente, contradictoria o malformada nunca se convierte en `Proved`. El núcleo no tiene dependencias ni toca el sistema de archivos; la UI no lee archivos ni ejecuta verificación.

- S6: «Falta una forma de retroceder si aceptas enunciados sin querer o si aceptas todos» — decisión: «Deshacer la última, guardada en disco (recomendado)»; «No, solo deshacer por ahora (recomendado)» (sin aceptar por teorema).
- S7: «Como acepto uno solo» — decisión: «Sí, ambas cosas (recomendado)»: aceptar de a un teorema, junto con el filtro.
- S8: «Quiero poder filtrar los teoremas, para ver solo los que estan pendientes por aceptar. Quizas con un selector en la parte superior del recuadro de teoremas» — decisiones: «Todos / Pendientes de aceptar (recomendado)» y «Solo lista Lean; flechas recorren lo visible (recomendado)».
- S9: «Usa colores para los iconos, los aceptados en verde, los no aceptados en gris. Los iconos de la barra inferior tambien quiero que tengan colores» (con captura del pie: «0 probadas», «0 con sorry», «0 fallidas», «4 pendientes», «2 sin contrato»).

## Tasks
- [x] T1 (S3, S5) Normalizar enunciados: quitar comentarios Lean (`--`, `/- -/` anidados) y espacios sobrantes; dominio puro · inline · e2baba3
- [x] T2 (S3, S5) Comparar base y actual por nombre: `Changed`, `New`, `Removed`, `Unchanged` y duplicados · inline · e2baba3
- [x] T3 (S2, S5) Puerto `StatementBaseline`, caso de uso para calcular y aceptar, y adaptador de archivo en `.proofview/baseline/` · worker · 03d4bb0
- [x] T4 (S4) Insignia en el panel Lean, acción «Aceptar enunciados» y contador en el pie, sin tocar `Standing` ni `Coverage` · worker · d910cd0
- [x] T5 (S2, S3, S4) Documentar: README, ADR 0003 (alcance y no objetivos) y ayuda de la acción · inline · 2764f19
- [x] T6 (S6, S2, S5) Deshacer la última aceptación: la base anterior se conserva en disco (`.prev`), tecla `z` y botón, un solo nivel · worker · f14a0c3
- [ ] T7 (S7, S2, S5) Aceptar un solo teorema (y aceptar un desaparecido): dominio puro `accept_theorem`, caso de uso con comprobación de que la base no cambió desde la comprobación, botón por teorema pendiente · worker · commit pendiente
- [ ] T8 (S8) Filtro «Todos / Pendientes de aceptar» arriba del recuadro de teoremas, flechas sobre lo visible, pie «(filtrado)» · worker · commit pendiente
- [ ] T9 (S9) Colores en los iconos: insignias de enunciado (aceptados en verde, no aceptados en gris) y contadores/estados del pie y de los teoremas (probada, sorry, fallida, pendiente, sin contrato); la forma del glifo se conserva, el color es un refuerzo · worker · commit pendiente

## Diseño y criterios de aceptación

### T1 — Normalización
`crates/core/src/domain/` (nuevo módulo junto a `symbols.rs`). Entrada: `Theorem.statement`. Reglas: quita comentarios de línea y de bloque anidados, colapsa cualquier secuencia de espacios en blanco a uno y recorta los extremos. Conserva todo lo demás, incluidas mayúsculas y símbolos. Debe distinguir el texto de dos enunciados que solo difieren en comentarios o espacios (iguales) de los que difieren en un token (distintos). Pruebas: comentario dentro de binder, bloque anidado, `--` dentro de un bloque, Unicode, cadena vacía.
Fuera de alcance de T1: el escáner (`crates/adapters/src/lean.rs`) corta el enunciado en el primer `:=` aunque esté en un comentario. Documentarlo como limitación conocida; corregirlo es un cambio de contrato del escáner y requiere su propia tarea con pruebas de preservación.

### T2 — Comparación
Dominio puro, estilo `drift.rs`: recibe la base `[(nombre, enunciado normalizado)]` y los teoremas actuales; devuelve por nombre `Unchanged | Changed | New` y la lista de `Removed`. Nombres duplicados en cualquiera de los dos lados: marcar `Ambiguous` en vez de elegir uno. Un renombrado aparece como `Removed` más `New`; no se infiere. Sin base para ese archivo es un estado propio (`NoBaseline`), nunca `Unchanged`.

### T3 — Base y adaptador
- Puerto en `crates/core/src/ports/` con `load(lean_path)` y `save(lean_path, entries)`; el caso de uso en `application/` compone escáner, normalización y comparación.
- Adaptador en `crates/adapters/`: archivo versionado por cada Lean (ruta relativa al workspace), escritura atómica, formato simple con versión y suma de verificación como la caché. Base ausente → `NoBaseline`; base corrupta, de otra versión o ilegible → estado de error visible con el motivo, nunca «sin cambios».
- Confianza: `.proofview/` se confía como el checkout, igual que la caché; quien pueda escribir allí puede ocultar un cambio. Decirlo en el README.
- Modo de archivos sin workspace: la función queda deshabilitada con un mensaje, como «Verificar».
- Risk: item 1 (escribe datos del usuario) y item 3 si se toca el contrato del escáner. Verificación independiente de T3.

### T4 — UI
Insignia separada junto al nombre del teorema: «Sin base», «Sin cambios», «Cambió», «Nuevo», «Ambiguo»; los `Removed` se listan en un resumen del archivo. Acción «Aceptar enunciados» (tecla y botón) que guarda la base del archivo abierto tras confirmar; aceptar no cambia ningún veredicto. `Standing`, `Coverage` y el peor-caso quedan intactos (prueba de preservación). Debe seguir las reglas de rendimiento de `ui-performance.md`: nada de recálculo por cuadro, solo al cargar, guardar o aceptar.

### T5 — Documentación
README (qué hace, qué no: no demuestra debilitamiento ni suficiencia), ADR 0003 con alcance y no objetivos, y el texto de ayuda de la acción.

## Fuera de alcance (futuro)
Heurística de debilitamiento, comprobación con Lean de que el enunciado nuevo implica el viejo, base desde git, base ligada al estado aprobado del revisor (ADR 0003), inferir renombrados, escáner para `example`, `private` y declaraciones indentadas.

### T7 — Aceptar uno (S7)
- Dominio (`domain/statement.rs`): `accept_theorem(baseline: Option<&[(String,String)]>, snapshot: &[(String,String)], name: &str) -> Result<Vec<(String,String)>, String>`. Devuelve la base nueva: la entrada de `name` reemplazada (en su sitio) o añadida (al final) con el texto del snapshot; si `name` está en la base y ya no en el snapshot, se quita (aceptar un desaparecido). Errores, sin elegir: nombre repetido en la base o en el snapshot (ambiguo), nombre que no está en ninguno. El resto de entradas queda idéntico y en orden.
- `StatementCheck` pasa a llevar la base que se comparó (`baseline: Option<Vec<..>>`). `accept_statement(store, key, &check, name)`: vuelve a cargar la base y, si difiere de `check.baseline`, devuelve `Err` («la base cambió; vuelve a comprobar») en vez de pisarla; si coincide, guarda `accept_theorem(...)`. Reutiliza `save`, así que conserva el `.prev` y `z` deshace también esta aceptación.
- UI: botón por teorema en `≠ Cambió`, `+ Nuevo` o `∅ Sin base`, y por cada nombre de «Desaparecidos»; no aparece en `= Sin cambios` ni en `≈ Ambiguo`. Mismas condiciones que «Aceptar enunciados» (workspace, comprobación lista, actividad ociosa) y misma guarda de respuestas viejas; aviso «Aceptado <nombre>».
- Sin base guardada: aceptar uno crea la base solo con ese teorema; el resto queda `+ Nuevo`.

### T8 — Filtro (S8)
- Selector «Todos | Pendientes» en el encabezado del recuadro Lean. Pendiente = estado distinto de `= Sin cambios` (Sin base, Cambió, Nuevo, Ambiguo). Solo actúa con la comprobación `Ready`; si está pendiente, fallida o sin workspace, el selector queda deshabilitado y se ve todo.
- Con «Pendientes» la lista Lean muestra solo las funciones con al menos un teorema pendiente (se ocultan las «Sin contrato»). Los «Desaparecidos» siguen visibles. El panel Rust no cambia.
- Las flechas ↑↓ recorren las funciones visibles; el pie dice «Función k de n (filtrado)». Si la función seleccionada queda oculta, la selección pasa a la visible más cercana.
- Con la lista virtualizada, el número de elementos y el mapa «posición visible → función» se recalculan solo al cambiar el filtro o el resultado de la comprobación (no por cuadro); la posición de scroll se conserva cuando es posible. Estado vacío: «Nada pendiente de aceptar».
- El filtro no persiste entre sesiones. No cambia `Standing`, `Coverage` ni los contadores.
- Orden: T7 antes que T8 (tocan los mismos archivos de la UI).

### T9 — Colores (S9)
- Enunciados: `= Sin cambios` en verde; `∅ Sin base`, `≠ Cambió`, `+ Nuevo` y `≈ Ambiguo` en gris, como pidió el usuario (no se distinguen por color entre sí: siguen distinguiéndose por glifo y etiqueta).
- Estados de prueba, en el pie y en cada teorema/función/fila de archivo: `✓ Probada` verde, `! Con sorry` ámbar, `✕ Fallida` rojo, `~ Desactualizada` y `? Sin verificar` tonos propios apagados, `○ Sin contrato` gris. Paleta nueva en `style.rs` con contraste suficiente sobre el fondo oscuro (probar contra `PAGE`/`PANEL`).
- La forma del glifo y la etiqueta de texto se conservan: el color solo refuerza (accesibilidad); ningún estado depende únicamente del color.
- Sin cambios de comportamiento ni de datos; pruebas unitarias del mapeo estado → color y una prueba de que cada estado conserva su glifo y etiqueta. Se hace después de T7 y antes de T8 (mismos archivos de UI).

## Log
- L1: «Perfecto, ahora del resto de odd quedan cosas pendientes?» → «dale» (tildar T6 de proofview-mvp y planificar T7).
- L2: Elegida «Teoremas debilitados» para planificar primero.
- L3: Decisiones del usuario: base «Instantánea en .proofview (recomendado)»; alcance v1 «Solo "el enunciado cambió" (recomendado)»; UI «Dimensión aparte (recomendado)».
- L4: Exploración de solo lectura: el teorema es `{nombre, línea, enunciado, has_sorry}` con `trim()` como única normalización; nada persiste enunciados; ningún código usa git; el drift por función es código puro no conectado a la app; ADR 0003 (borrador) propone la dimensión de revisión aparte. Preguntas abiertas que esta versión resuelve o excluye: base, alcance semántico, normalización, renombrados, dimensión, escáner, confianza, cableado.
- L5: T1 y T2 hechas en `crates/core/src/domain/statement.rs` (`normalize_statement`, `snapshot`, `compare_statements`, `StatementState`, `StatementReport`), 9 pruebas en `crates/core/tests/statement.rs`, RED visto (módulo inexistente) y `make ci` verde. Un bloque `/-` sin cerrar se conserva tal cual; `--` y `/-` dentro de cadenas son texto. Hallazgo para T3: `load_review` descarta los teoremas que no enlazan con ninguna función (`Review.linked` solo trae los enlazados), así que la base y la lista de desaparecidos necesitan todos los teoremas de los archivos Lean; T3 debe exponerlos desde `load_review` o leerlos por separado.
- L6: Decisiones de diseño de T3 (derivadas de L5): (a) la base se guarda por *target* (clave = ruta del Rust relativa al workspace) y cubre todos los teoremas de sus archivos Lean concatenados, igual que `load_review`; reemplaza «por archivo Lean» del diseño original. (b) Un caso de uso propio `check_statements` lee los teoremas del target (todos, enlazados o no) sin cambiar `Review`, para no romper sus constructores. (c) `StatementCheck` lleva el `snapshot` que se comparó y `accept_statements` guarda exactamente ese snapshot, no vuelve a leer el disco: lo aceptado es lo que el usuario vio. (d) Una base ilegible, corrupta o de otra versión da `Err(motivo)`, nunca «sin cambios».
- L7: T3 hecha por worker (03d4bb0): `ports/statements.rs`, `application/statements.rs` (`check_statements`, `accept_statements`) y `adapters/src/baseline.rs` (`FsBaseline`, `.proofview/baseline/<sha256 de la clave>.txt`, formato `proofview-baseline v1` con suma de verificación, escritura atómica, rechaza enlaces simbólicos y archivos no regulares). 9 pruebas de core y 17 de adaptador; RED visto (módulos inexistentes). `make ci` verde. Pendiente: verificación independiente (Risk: item 1) y cableado en la app (T4).
- L8: Verificación independiente de T3 (gentle-ai-verify, Risk: item 1): S2 y S5 cumplidos, sin bloqueantes; 8 de 8 puntos PASS (carga fail-closed, sin escritura fuera de `.proofview/baseline`, escritura atómica, `accept` guarda el snapshot comparado, Lean ilegible => Err, teoremas sin enlace incluidos, core sin dependencias, roundtrip). Avisos no bloqueantes: no se hace `sync_all` del directorio padre (durabilidad ante corte de luz) y hay una ventana mínima entre la comprobación de enlaces simbólicos y la escritura, que exige un escritor dentro de `.proofview/` (ya de confianza). Se añadieron sus dos pruebas propuestas (nombre con espacio final/vacío y statement vacío; enlace simbólico en lugar del archivo).
- L9: T4 hecha por worker (d910cd0): insignias «Sin base ∅ / Sin cambios = / Cambió ≠ / Nuevo + / Ambiguo ≈» junto a cada teorema, resumen «Contratos · N cambió · M nuevos · K desaparecido» y lista de desaparecidos en el panel Lean, acción «Aceptar enunciados» (tecla `a` + botón, sin diálogo, aviso en el pie), cableado en `main.rs` con `FsBaseline` y clave relativa al workspace. El cálculo se hace al abrir, recargar y aceptar, con guarda de respuestas viejas (epoch + workspace + archivo); el render solo lee un mapa precalculado. `Standing`, `Coverage` y `review_states` intactos (prueba de preservación). 39 pruebas de la app, ida y vuelta con los adaptadores reales en `main.rs`, `make ci` verde. El worker no vio RED limpio: lo sustituyó desactivando la guarda de respuestas viejas y viendo fallar su prueba. NO verificado visualmente: posición de insignias, glifos en la fuente mono, ancho de barra en ventana estrecha, bloque de desaparecidos y pie con varios avisos.
- L10: T5 hecha (2764f19): sección «Statement changes» en el README (qué muestra, tecla `a`, normalización, formato y confianza de la base; no demuestra debilitamiento) y sección «Implemented so far» en el ADR 0003 con alcance y no objetivos. El README tenía cambios sin commitear del usuario («Local development»); solo se commiteó la sección nueva y esos cambios siguen sin commitear en el árbol. Pendiente del usuario: verificación visual de T4 (insignias, glifos, barra estrecha, desaparecidos, pie).
- L11: Petición del usuario tras probar la app: «Falta una forma de retroceder si aceptas enunciados sin querer o si aceptas todos». Decisiones: deshacer la última aceptación con la base anterior guardada en disco (sobrevive a cerrar y reabrir), un nivel; sin aceptación por teorema por ahora. Diseño T6: `save` conserva lo que había en `<hash>.prev.txt` (si no había base, un marcador «ninguna»); `undo` restaura esa base (o borra la actual si el marcador dice «ninguna») y elimina el `.prev`; el puerto gana `has_previous` y `undo`; `StatementCheck` lleva `can_undo`; la UI usa `z` y «Deshacer aceptación (z)», habilitado con workspace, comprobación lista, `can_undo` y actividad ociosa; tras deshacer se vuelve a comprobar y el pie dice «Aceptación deshecha». Risk: item 1 (escribe y borra datos del usuario).
- L12: T6 hecha por worker (f14a0c3): `has_previous`/`undo` en el puerto, `can_undo` en `StatementCheck`, `undo_statements`; `FsBaseline::save` conserva la base anterior en `<hash>.prev.txt` (marcador «ninguna» si no había; sin `.prev` si la actual estaba corrupta, para no bloquear la recuperación); `undo` restaura o borra la actual y elimina el `.prev`; un segundo deshacer da el error «nothing to undo». UI: tecla `z` y botón «Deshacer aceptación (z)», con la misma guarda de respuestas viejas, nueva comprobación y aviso «Aceptación deshecha». 15 pruebas nuevas de adaptador (32 en total), 3 de core, 2 unitarias y 1 gpui en la app (42 en total), ida y vuelta real en main.rs, `make ci` verde. Las pruebas de la app no tienen un RED separado. NO verificado visualmente: el botón en la barra (tres botones en ventana estrecha), su color deshabilitado y el pie con dos avisos; `z` se probó con helpers, no con una pulsación real.
- L13: Corrección: en L5-L11 las líneas de T3 y T5 de la lista de tareas se corrompieron al registrar sus hashes (un escape octal en una sustitución); se restauraron desde el texto del plan.


- L14: El usuario preguntó «Como acepto uno solo» (hoy imposible) y pidió el filtro; decisiones S7 y S8. Diseño en «T7» y «T8». Riesgo T7: ítem 1 (escribe datos) con verificación independiente.
- L15: Petición del usuario: «Usa colores para los iconos, los aceptados en verde, los no aceptados en gris. Los iconos de la barra inferior tambien quiero que tengan colores». Se planifica como T9 (S9) y se ejecuta después de T7 para no pisar los mismos archivos de UI.
