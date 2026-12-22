# pr00fview MVP: contratos Lean junto al código
Editor GPUI para verificación humana de código hecho por IA (Rust vía Aeneas → Lean).
Repo: ~/Projects/pr00fview. Fixture: ~/Projects/bevy (liquid-sim).

## Specs
- S1: "visualizar y editar el codigo" (MVP: solo lectura primero; edición en T6).
- S2: "revisar las propiedades declaradas con lean y compararlas con el codigo" (enlace fn Rust ↔ teorema Lean, estado real de la prueba).
- S3: "integrar al humano de la mejor manera en el desarrollo hecho por IA. Y optimizar el proceso de revision de codigo" (post-MVP: diff semántico, detección de teoremas debilitados, ingesta de cambios de agentes).
- S4: Decisión: edición reusando crates de Zed (editor/text), sujeto a spike de licencia GPL-3 y tiempo de compilación.
- S5: Decisión: solo Rust (vía Aeneas) en el MVP.
- S6: Decisión: función estrella del MVP = "Contratos junto al código".
- S7: Decisión: repo nuevo separado, liquid-sim como fixture.

- S8: "Definir el modelo e implementar T2". Para liquid-sim, verificar explícitamente una instantánea de entradas confiables en un directorio aislado, sin bloquear al consumidor ni reutilizar artefactos anteriores. Usar check.sh (extract.sh → compilación de GridIndex → Lean sobre GridBounds).
  - Por teorema identificado, Proved requiere éxito y evidencia de Lean (#print axioms) sin sorryAx ni axiomas ajenos a propext, Classical.choice y Quot.sound. HasSorry incluye dependencias con sorryAx. Failed ante error de proceso, evidencia ausente o no admitida; conservar diagnósticos. Stale si las entradas ya no coinciden al consultar el resultado.
  - Alcance: Rust, contrato y scripts del fixture; se confía en herramientas y bibliotecas fijadas. No garantiza suficiencia del contrato ni equivalencia semántica del enlace de T1. Cambios de dependencias externas requieren nueva ejecución. Sin caché ni UI en T2.

## Tasks
- [x] T0 Scaffold workspace + spike GPUI read-only (S1,S2,S7) · inline · 3c05baa
- [x] T1 verify-core: escáneres Rust/Lean + enlace por nombre calificado (S2,S5) · inline · 3c05baa
- [x] T2 Módulo `verify`: subproceso async de extract.sh + lean, estado Proved/HasSorry/Failed/Stale (S2,S5,S8) · worker · 535febe · revisión sin bloqueantes (ack no vigente)
- [x] T3 Hash por función + caché en disco para drift (S2) · worker · 290b869, bfb21c3 · ver t3-drift-cache.md
- [x] T4 UI de contratos: estados reales, arreglar indentación/fuente mono/línea larga, app_id Wayland, clic fn↔teorema, vista de cobertura (S2,S6) · worker · ver verification-ui.md
- [x] T5 Spike de decisión: crates de Zed vs editor mínimo (licencia, tiempo de build) (S4) · inline · docs/adr/0004-editing-surface.md · recomienda editor mínimo; tiempo de build NO medido
- [x] T6 Edición + re-chequeo incremental al guardar (S1,S4) · ver editor-buffer.md (T6a–T6e)
- [~] T7 Post-MVP: diff semántico, teoremas debilitados, ingesta de agentes, checklist (S3) · teoremas debilitados (T7a, «el enunciado cambió») implementado en weakened-theorems.md; falta verificación visual; diff semántico, ingesta de agentes y checklist sin planificar

## Log
- L1: "Quiero inventar una aplicacion con GPUI que sea una especie de editor de codigo, pensado para verificacion humana, que me permita visualizar y editar el codigo y revisar las propiedades declaradas con lean y compararlas con el codigo. La idea es integrar al humano de la mejor manera en el desarrollo hecho por IA. Y optimizar el proceso de revision de codigo"
- L2: "Ayudame a planificarlo"
- L3: Respuestas: edición = "Reusar crates de Zed (editor/text)"; lenguajes = "Solo Rust (vía Aeneas)"; MVP = "Contratos junto al código"; proyecto = "Repo nuevo separado".
- L4: "Dale" (crear repo ~/Projects/pr00fview con esqueleto + spike).
- L5: "El resto esta redactado en odd?" (se creó este documento retroactivamente).
- L6: "Dale" → "Definir el modelo e implementar T2". Solo T2. Estimación: ~350 líneas, ask-on-risk. Risk: item 4 (ejecución asíncrona y cambios de entradas).
- L7: Corte T2 535febe (683 líneas). 24 pruebas + 1 real aislada y verificación independiente OK. Sin timeout. RDD high/high_risk pendiente: review-dd0ad4d84dddc493.
- L8: review-dd0ad4d84dddc493 (535febe, 4 lentes) terminó sin hallazgos bloqueantes. El acknowledge-approved devolvió not-current porque HEAD avanzó; la autoridad no se quemó. Avisos para trabajo aparte: Run.verdicts público salta Stale (R2); prueba real de check.sh solo bajo #[ignore] (R3-001); sin cancelación ni timeout de check (R3-002, R4-001); .aeneas compartido en ejecuciones concurrentes (R3-003); snapshot fallido se confunde con spec vacío (R3-004).
- L9: Avisos R3-002/R4-001 y R3-004 de T2: `check_with`/`check_blocking_with` con timeout opcional que mata el grupo de procesos (sin timeout por defecto; soltar el future no detiene el check), y pruebas que fijan que un snapshot fallido devuelve cero veredictos con `diagnostics.error`. Quedan abiertos R2 (Run.verdicts público), R3-001 y R3-003.
- L10: Selector de workspace: `pr00fview [<carpeta>]` descubre `src/**/*.rs` y `verification/*.lean`, lista los archivos en un panel lateral y permite cambiar con "Abrir…". El modo de tres argumentos se conserva. Sin documento propio (tarea chica).
- L11: Extensiones de coloreado (Rust/Lean) en `odd/tasks/syntax-highlight.md`. Siguiente: T4 (estados reales de verificación en la UI).
- L12: T5 spike: `editor`, `text`, `rope`, `language` de Zed son GPL-3.0-or-later; `editor` depende de ~100 crates internos. Propuesta (ADR 0004, draft): editor mínimo sobre gpui para T6. Pendiente del dueño confirmar postura sin GPL; compilación en frío de Zed no medida.
- L13: Primitivos de gpui 0.2.2 medidos (ADR 0004): IME, portapapeles y acciones existen; el ejemplo input.rs es de una línea; no hay undo ni edición multilínea. T6 se divide antes de empezar: buffer+undo detrás de un puerto, luego la vista.
