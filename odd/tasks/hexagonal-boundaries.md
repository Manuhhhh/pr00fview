# Proofview — límites hexagonales antes de T3
Base: 535febe. Refactor de ADR-0001 sobre el comportamiento de T1 y T2.

## Specs
- S1: "Refactoricemos" — aplicar la propuesta de separar crates/app (composición y ui/), crates/core (domain/, application/, ports/) y crates/adapters (Rust, Lean, Aeneas y filesystem). Dependencias: app → core y adapters; adapters → core. El dominio no conoce implementaciones externas.
- S2: "Refactoricemos" — mantener el comportamiento actual: lectura, análisis, enlace, presentación, comandos y verificación T2. Sin implementar T3 ni rediseñar la UI.

## Tasks
- [ ] T1 Separar núcleo y adaptadores y conectar la app (S1,S2) · worker · en curso · Risk: item 3 (API compartida), 5 (workspace).

## Log
- L1: "Refactoricemos"
- L2: Rama refactor/hexagonal-boundaries. Conservar la API verify_core, pruebas y fixtures; actualizar los ADR propuestos. Estimación ~350 líneas nuevas más movimientos, ask-on-risk.
