# SemVer para release
Regla de integración local para GitLab CI en proofview.

## Specs
- S1: "Quiero que este proyecto maneje versionado semantico y antes de cada merge a la rama release se tenga que definir una version"
- S2: "Versión explícita en Cargo.toml (recomendado)" — comparar workspace.package.version con release usando precedencia SemVer estrictamente superior.
- S3: "CI y protección de rama (recomendado)" → "Preparar GitLab CI localmente". Validar en merge requests a release, probar localmente y documentar configuración pendiente sin publicar nada.

## Tasks
- [x] T1 Validación SemVer y GitLab CI, pruebas y documentación (S1-S3) · worker · bfc0bff, integrada en c8ebfb5 · Risk: item 5 (CI)

## Log
- L1: "Quiero que este proyecto maneje versionado semantico y antes de cada merge a la rama release se tenga que definir una version"
- L2: "Versión explícita en Cargo.toml (recomendado)" y "CI y protección de rama (recomendado)".
- L3: "Preparar GitLab CI localmente". No hay remoto ni rama release local. Estimación ~200 líneas; ask-on-risk.
- L4 (2026-12-24): "sí, actualizá esos cuatro documentos". T1 se marca hecha: bfc0bff está en `develop` por c8ebfb5. El control no está activo: según `docs/release.md`, falta aplicar la configuración de GitLab.
