# Proofview — límites hexagonales antes de T3
Base: 535febe. Refactor de ADR-0001 sobre el comportamiento de T1 y T2.

## Specs
- S1: "Refactoricemos" — aplicar la propuesta de separar crates/app (composición y ui/), crates/core (domain/, application/, ports/) y crates/adapters (Rust, Lean, Aeneas y filesystem). Dependencias: app → core y adapters; adapters → core. El dominio no conoce implementaciones externas.
- S2: "Refactoricemos" — mantener el comportamiento actual: lectura, análisis, enlace, presentación, comandos y verificación T2. Sin implementar T3 ni rediseñar la UI.

## Tasks
- [ ] T1 Separar núcleo y adaptadores y conectar la app (S1,S2) · worker · d744267 · bloqueado: configurar review-risk · Risk: item 3 (API compartida), 5 (workspace).

## Log
- L1: "Refactoricemos"
- L2: Rama refactor/hexagonal-boundaries. Conservar la API verify_core, pruebas y fixtures; actualizar los ADR propuestos. Estimación ~350 líneas nuevas más movimientos, ask-on-risk.
- L3: "Sí, retirar la carpeta anterior". Se retiró crates/verify-core tras comparar las pruebas y fixtures.
- L4: Corte 535febe..d744267: 42 archivos, +1648/-518 con movimientos. 56 pruebas + liquid-sim real OK. CLI idéntica en 4 casos; Hyprland detectó ventana, captura no disponible. Verificación independiente S1 y S2 OK. docs-check OK en 4 documentos preparados para el siguiente commit.
- L5: RDD high/high_risk, review-456e8a5cccdea721 bloqueada por falta de modelo para review-risk. Conservar HEAD hasta resolver la revisión; luego commit de documentación.
