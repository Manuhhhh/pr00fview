# Pr00fview — consolidación antes de T3
Rama feat/engineering-baseline, base d744267. Sin publicar ni mezclar ramas.

## Specs
- S1: "Vamos con eos" — "Quality gates" / "Clippy, formato, pruebas y dependencias en CI." GitLab CI local, incluir pruebas de arquitectura existentes.
- S2: "Vamos con eos" — "AGENTS.md" / "Establecer reglas de desarrollo para agentes de IA."
- S3: "Vamos con eos" — "Benchmarks" / "Medir rendimiento antes de optimizar." Referencia reproducible antes de T3.

## Tasks
- [x] T1 Controles de calidad GitLab CI (S1) · worker · 8b2565f, 098cf8f · Risk: item 5 (CI) · cerrado con límites: pipeline GitLab sin probar, sin cargo deny/audit (ver L7)
- [x] T2 Convenciones de desarrollo (S2) · inline · fca8460
- [x] T3 Benchmarks y referencia medida (S3) · worker · 910d20e

## Log
- L1: "Vamos con eos"
- L2: Fase de consolidación aprobada. SemVer en feat/release-semver; revisiones anteriores sin cerrar. Estimación ~350 líneas nuevas más prueba arquitectónica preexistente (486); separar controles y mediciones. ask-on-risk.
- L3: fca8460 (48 líneas). Rutas y comandos contrastados. RDD medium, under_budget, no requiere revisión.
- L4: 910d20e (298 líneas), RDD medium under_budget. 9 mediciones, 15 muestras por etapa. Enlace grande: 24,160 ms. Siguiente corte: prueba de arquitectura existente y después CI.
- L5: 8b2565f (486 líneas, prueba preexistente en corte separado), medium under_budget. CI local: fmt y Clippy corregidos; 70 OK, 1 fixture optativo omitido. Comparación de CLI y parser OK. Sin runner GitLab.
- L6: Verificación independiente de T1 (Risk: item 5). `bash ci/quality.sh` sale 0: fmt, clippy `-D warnings`, 20 resultados de prueba OK incl. architecture; fixture Lean optativo omitido. `.gitlab-ci.yml` parsea y sus reglas son coherentes. NO probado: pull de `rust:1.99.1`, paquetes apt en la imagen, caché, tiempo en frío, reglas MR/push (origin es GitHub, sin runner GitLab). Brecha: sin `cargo deny`/`audit`, "dependencias" cubre solo deriva de Cargo.lock y reglas de aristas; sin avisos, licencias ni fuentes. T1 sigue abierto.
- L7: Usuario elige cerrar T1 como está (opción 1). Pendientes aparte, no hechos: `cargo deny` + `deny.toml`; workflow de GitHub Actions que corra `ci/quality.sh` (origin es GitHub).
