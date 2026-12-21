# Proofview T7a — detectar que el enunciado de un teorema cambió
Plan, sin implementar. Parent: odd/tasks/proofview-mvp.md T7 (S3). Primera versión: avisar que un enunciado cambió respecto de una base aceptada; no afirma que el teorema se debilitó.

## Specs
- S1: «Teoremas debilitados» — elegido entre diff semántico, teoremas debilitados, ingesta de cambios de agentes y checklist, para planificar primero.
- S2: «Instantánea en .proofview (recomendado)» — la base es una instantánea de enunciados que un adaptador guarda en `.proofview/` y el usuario acepta; no usa git ni el estado aprobado del revisor.
- S3: «Solo "el enunciado cambió" (recomendado)» — compara texto normalizado y marca cambiado, nuevo o desaparecido, sin afirmar que se debilitó. La heurística de debilitamiento y la comprobación con Lean quedan fuera de esta versión.
- S4: «Dimensión aparte (recomendado)» — una insignia propia junto al teorema, separada de Probada/Fallida; no se agrega un valor a `Standing`.
- S5: AGENTS.md: una coincidencia de nombre no es una prueba; evidencia ausente, contradictoria o malformada nunca se convierte en `Proved`. El núcleo no tiene dependencias ni toca el sistema de archivos; la UI no lee archivos ni ejecuta verificación.

- S6: «Falta una forma de retroceder si aceptas enunciados sin querer o si aceptas todos» — decisión: «Deshacer la última, guardada en disco (recomendado)»; «No, solo deshacer por ahora (recomendado)» (sin aceptar por teorema).

## Tasks
- [x] T1 (S3, S5) Normalizar enunciados: quitar comentarios Lean (`--`, `/- -/` anidados) y espacios sobrantes; dominio puro · inline · e2baba3
- [x] T2 (S3, S5) Comparar base y actual por nombre: `Changed`, `New`, `Removed`, `Unchanged` y duplicados · inline · e2baba3
- [x] Cd4bb0
- [x] T4 (S4) Insignia en el panel Lean, acción «Aceptar enunciados» y contador en el pie, sin tocar `Standing` ni `Coverage` · worker · d910cd0
- [x] W64f19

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
