# T3: hash por función y caché en disco para drift
Rama feat/t3-drift-cache (base 413b9aa). Sin publicar ni mezclar ramas. Origen: T3 de odd/tasks/pr00fview-mvp.md.

## Specs
- S1: "Hash por función + caché en disco para drift (S2)" (T3 de pr00fview-mvp.md).
- S2: Decisión: "Drift por función + caché por snapshot". El hash por función solo atribuye QUÉ función cambió. Nunca se reutiliza un veredicto por mirar una sola función (docs/adr/0002: "Hashing only a function misses changes in its callees and imported proofs").
- S3: Decisión: "Archivos en .pr00fview/cache, sin deps nuevas". Un archivo por clave, formato versionado, escritura atómica (temp + rename). Un archivo corrupto, truncado o de otra versión es un miss. `pr00fview-core` sigue sin dependencias; el hash y el disco viven en `crates/adapters`.
- S4: Decisión: "Huella de manifiestos de versión; sin huella, miss". La toolchain compartida `.aeneas` entra en la clave. Si no se puede calcular la huella, no se cachea. Un cambio de toolchain exige una nueva ejecución.
- S5: Clave canónica y versionada (formato `v1`): SHA-256 sobre el contenido de todas las entradas del snapshot (ruta, longitud y bytes), la huella de la toolchain y la versión de política de confianza. Entrada desconocida = miss.
- S6: Solo se escribe en caché una ejecución completa: sin `diagnostics.error` y con `exit_code == Some(0)`. Nunca se reutiliza un fallo de proceso, timeout ni snapshot fallido. Un acierto devuelve exactamente los veredictos y diagnósticos originales y su frescura se sigue juzgando contra las entradas actuales.
- S7: Lo que falte, contradiga o esté mal formado nunca se convierte en `Proved` (AGENTS.md).
- S8: Alcance de la huella de toolchain: `bin/aeneas`, `bin/charon`, `bin/charon-driver`, `bin/rust-toolchain` (contenido) y los nombres de las entradas de primer nivel de `.aeneas`. No cubre las bibliotecas de Lean ni mathlib; se documenta como supuesto de confianza y se limpia la caché borrando `.pr00fview/cache`.

## Tasks
- [x] T1 SHA-256 sin dependencias en adapters, con vectores NIST, y hash por función con extensión (S2,S5) · worker · commit `feat(adapters)` · Risk: none
- [x] T2 Drift por función: dominio puro que compara huellas previas y actuales (S2) · worker · commit `feat(core)` · Risk: none
- [x] T3 Caché en disco y huella de toolchain, integrada en `check` (S3-S8) · worker · 290b869 + fix de verificación · Risk: item 1 (escribe datos en el proyecto), 3 (API pública nueva)

## Log
- L1: "Vamos con t3"
- L2: Respuestas a las decisiones de diseño: "Drift por función + caché por snapshot (Recomendado)", "Archivos en .pr00fview/cache, sin deps nuevas (Recomendado)", "Huella de manifiestos de versión; sin huella, miss (Recom.)".
- L3: T1+T2 por worker, quality.sh OK (exit 0), Cargo.lock sin cambios. Duplicados por nombre: la n-ésima aparición es la identidad. Riesgo conocido: el escáner de extensión es un lexer ligero, no un parser.
- L4: T3 por worker (290b869, quality OK). Verificador independiente (Risk: item 1): S2-S6 y S8 PASS, S7 FAIL: un acierto no comparaba los teoremas guardados con los de la spec (entrada falsificada con checksum válido: `zzz` Proved, lista vacía o duplicado). Corregido: el acierto exige nombres iguales y en orden a los de la spec, si no es miss y se sobrescribe. Aviso 2 corregido: la lectura tampoco sigue symlinks en `.pr00fview`. Ambas guardas tienen una prueba que falla al quitarlas. Aviso 3 (toolchain modificada durante la corrida) queda documentado en el README, sin cambio.
- L5: Revisión nativa review-dcc237fcd8820b4c (9eca8b4..bfb21c3, 4 lentes, high) aprobada y quemada, sin bloqueantes. Avisos para trabajo aparte: entradas >64 MiB se escriben pero nunca se leen (R3-002, R4-unbounded); `Miss` también cubre corridas no almacenables (R3-001); el error de `load` se descarta (R4-load-error); sin evicción (R4); constante 65 sin nombre, doc de MemoFiles en el alias y referencia "(S6)" en el código (R2); la prueba de rechazo de no-regulares no ejercita ese caso (R3-003).
