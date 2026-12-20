# proofview MVP: contratos Lean junto al código
Editor GPUI para verificación humana de código hecho por IA (Rust vía Aeneas → Lean).
Repo: ~/Projects/proofview. Fixture: ~/Projects/bevy (liquid-sim).

## Specs
- S1: "visualizar y editar el codigo" (MVP: solo lectura primero; edición en T6).
- S2: "revisar las propiedades declaradas con lean y compararlas con el codigo" (enlace fn Rust ↔ teorema Lean, estado real de la prueba).
- S3: "integrar al humano de la mejor manera en el desarrollo hecho por IA. Y optimizar el proceso de revision de codigo" (post-MVP: diff semántico, detección de teoremas debilitados, ingesta de cambios de agentes).
- S4: Decisión: edición reusando crates de Zed (editor/text), sujeto a spike de licencia GPL-3 y tiempo de compilación.
- S5: Decisión: solo Rust (vía Aeneas) en el MVP.
- S6: Decisión: función estrella del MVP = "Contratos junto al código".
- S7: Decisión: repo nuevo separado, liquid-sim como fixture.

## Tasks
- [x] T0 Scaffold workspace + spike GPUI read-only (S1,S2,S7) · inline · 3c05baa
- [x] T1 verify-core: escáneres Rust/Lean + enlace por nombre calificado (S2,S5) · inline · 3c05baa
- [ ] T2 Módulo `verify`: subproceso async de extract.sh + lean, estado Proved/HasSorry/Failed/Stale (S2)
- [ ] T3 Hash por función + caché en disco para drift (S2)
- [ ] T4 UI de contratos: estados reales, arreglar indentación/fuente mono/línea larga, app_id Wayland, clic fn↔teorema, vista de cobertura (S2,S6)
- [ ] T5 Spike de decisión: crates de Zed vs editor mínimo (licencia, tiempo de build) (S4)
- [ ] T6 Edición + re-chequeo incremental al guardar (S1,S4)
- [ ] T7 Post-MVP: diff semántico, teoremas debilitados, ingesta de agentes, checklist (S3)

## Log
- L1: "Quiero inventar una aplicacion con GPUI que sea una especie de editor de codigo, pensado para verificacion humana, que me permita visualizar y editar el codigo y revisar las propiedades declaradas con lean y compararlas con el codigo. La idea es integrar al humano de la mejor manera en el desarrollo hecho por IA. Y optimizar el proceso de revision de codigo"
- L2: "Ayudame a planificarlo"
- L3: Respuestas: edición = "Reusar crates de Zed (editor/text)"; lenguajes = "Solo Rust (vía Aeneas)"; MVP = "Contratos junto al código"; proyecto = "Repo nuevo separado".
- L4: "Dale" (crear repo ~/Projects/proofview con esqueleto + spike).
- L5: "El resto esta redactado en odd?" (se creó este documento retroactivamente).
