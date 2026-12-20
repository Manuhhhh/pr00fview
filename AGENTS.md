# Working on Proofview

Proofview helps people compare Rust code with Lean contracts. Preserve the distinction between **finding a contract**, **checking its proof** and **reviewing whether it is sufficient**.

## Choose the right layer

| Change | Location | Boundary |
| --- | --- | --- |
| Symbols, linking, grading, freshness | `crates/core/src/domain/` | Pure rules. No ports, application code or I/O. |
| Use cases and abstract interfaces | `crates/core/src/application/`, `crates/core/src/ports/` | Inject capabilities through ports. Keep `proofview-core` dependency-free, including tests. |
| Parsing, filesystem, Aeneas and Lean execution | `crates/adapters/` | The package is `verify-core`. Preserve its public Rust paths unless a migration is explicit. No GPUI. |
| Startup, CLI and presentation | `crates/app/` | Wire concrete adapters in `main.rs`. Render review data in `src/ui/`; do not parse files or run verification there. |

Use the existing Cargo workspace and inherited version. Prefer a module over a new crate unless the change needs a separate dependency boundary. Keep the `vendor/xattr` patch intact unless addressing that dependency directly.

## Protect verification evidence

- A name match is not a proof. A successful process exit alone is not proof evidence. Never turn missing, contradictory or malformed evidence into `Proved`.
- Preserve the original verdict and diagnostics. Check freshness against the current inputs before displaying a verdict as current. A toolchain change requires a new run.
- Use fake backends and disposable inputs by default. Never execute an unfamiliar checkout's scripts just because a file was opened. A temporary staging directory is **not** a sandbox: the toolchain is shared and may write caches.
- Keep blocking work off the GPUI thread. Preserve failure messages and CLI exit codes when refactoring.

## Validate a change

1. Read the affected public API and tests. Reproduce behavior changes with a focused failing test; use preservation checks for refactors.
2. Run the relevant suite, e.g. `cargo test --locked -p proofview-core` or `cargo test --locked -p verify-core`. Test domain rules with fakes and adapter behavior through public entry points.
3. Before handoff, run `bash ci/quality.sh` from the workspace root. Do not silence a lint, remove an assertion or weaken an architecture rule to make the check pass.
4. For performance claims, run `cargo bench --locked -p verify-core --bench contracts` before and after on the same machine. Record the toolchain, workload and results; do not compare a debug run with a release run.

The normal suite skips the real Lean fixture. Only run the [opt-in integration check](README.md#contract-verification-verify) with a trusted, explicitly authorized checkout. Report skipped checks and their reasons separately from passing tests.

Keep behavior, regression tests and relevant documentation together. Call out changes to public contracts, dependencies or trust assumptions. Do not publish, merge or change a release version as a side effect of unrelated work.
