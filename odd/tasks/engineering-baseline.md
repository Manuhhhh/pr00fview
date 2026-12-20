# Proofview — consolidación antes de T3
Rama feat/engineering-baseline, base d744267. Sin publicar ni mezclar ramas.

## Specs
- S1: "Vamos con eos" — "Quality gates" / "Clippy, formato, pruebas y dependencias en CI." GitLab CI local, incluir pruebas de arquitectura existentes.
- S2: "Vamos con eos" — "AGENTS.md" / "Establecer reglas de desarrollo para agentes de IA."
- S3: "Vamos con eos" — "Benchmarks" / "Medir rendimiento antes de optimizar." Referencia reproducible antes de T3.

## Tasks
- [ ] T1 Controles de calidad GitLab CI (S1) · worker · 8b2565f + CI en verificación · Risk: item 5 (CI)
- [x] T2 Convenciones de desarrollo (S2) · inline · fca8460
- [x] T3 Benchmarks y referencia medida (S3) · worker · 910d20e

## Log
- L1: "Vamos con eos"
- L2: Fase de consolidación aprobada. SemVer en feat/release-semver; revisiones anteriores sin cerrar. Estimación ~350 líneas nuevas más prueba arquitectónica preexistente (486); separar controles y mediciones. ask-on-risk.
- L3: fca8460 (48 líneas). Rutas y comandos contrastados. RDD medium, under_budget, no requiere revisión.
- L4: 910d20e (298 líneas), RDD medium under_budget. 9 mediciones, 15 muestras por etapa. Enlace grande: 24,160 ms. Siguiente corte: prueba de arquitectura existente y después CI.
- L5: 8b2565f (486 líneas, prueba preexistente en corte separado), medium under_budget. CI local: fmt y Clippy corregidos; 70 OK, 1 fixture optativo omitido. Comparación de CLI y parser OK. Sin runner GitLab.
