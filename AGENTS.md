# Working on Pr00fview

Pr00fview helps people review code in any language beside what checks it: tests, properties, contracts, theorems or whatever that language has. Extensions add each integration. Preserve the distinction between **finding a check**, **running it** and **reviewing whether it is sufficient**.

## Default local compiler: Flint

- Use GNU Make from the workspace root as the primary interface for developers and agents. `make check`, `make build`, `make test` and `make run` use `./flint` by default. Bare `make` opens the GUI; use `make build` for headless work. See `make help` for all targets.
- Use `COMPILER=cargo` only for an explicit override. `make fmt` always uses Cargo, also inside `make ci`: Flint has no command of its own to format. `make lint` uses Flint, whose toolchain needs the `clippy` component. After changing the Makefile, run `bash ci/test-make.sh`.
- The launcher uses the project-local installation or Flint on `PATH`. See [Local development](README.md#local-development) for setup. If Flint is unavailable or fails, report it explicitly; do not switch to Cargo in silence. Do not change global toolchains or install tools without authorization.
- A pass with Flint is enough: do not repeat a build, a lint or a test with Cargo. The GitHub workflows lint with the pinned Clippy, older than Flint's: when only they report a lint, reproduce it with `make lint COMPILER=cargo`. Cargo builds only where Flint is not installed: the GitHub workflows, the container of `make appimage` and Windows. Before packaging a release, push its branch and wait for the Linux and Windows workflows: they test with the compiler that builds it, and Windows compiles code that Linux does not.

## Running commands under Pr00fview

In a Pr00fview terminal, check `pr00fview --agents task list` before planning. Keep substantive work visible in [Tasks](README.md#the-task-list), including work delegated to internal subagents. Reuse matching tasks and add missing ones with `pr00fview --agents task add "<title>" --batch "<batch>"`. When spawning a Pr00fview worker, link its task with `--task <number>`. The orchestrator keeps assigning independent work while reviewing reports and marks each verified task with `pr00fview --agents task done <number>`.

Send builds, tests, lint, installs, benchmarks and anything heavy or over about 30 s through the command queue, which runs them in turn to spare the machine; quick things stay in your shell. Check `pr00fview --agents command list`, declare what is missing as a [command](README.md#commands-agents-declare) with `pr00fview --agents command set`, adding `--kind build|run|lint|check|test|install` so the button of that category lists it, and run it with `pr00fview --agents command run <label> --wait`, which returns its outcome, last log lines and exit code; give it a long tool timeout or run it in the background. A new line runs only once the user approves it: tell them and go on with other work. Delete worktrees only with `pr00fview --agents worktree remove <branch or folder>`, never with `rm` or `git worktree remove`.

## Branches

| Branch | Holds | How it changes |
| --- | --- | --- |
| `develop` | Ongoing work. | Branch features from it and merge them back. |
| `release/<version>` | One branch per release, such as `release/0.1.0`. | Cut from `develop`; only release fixes go in, and they are merged back into `develop`. |
| `main` | The latest published release. | Only moves to a published release branch, tagged `v<version>`. |

## Choose the right layer

| Change | Location | Boundary |
| --- | --- | --- |
| Symbols, linking, grading, freshness | `crates/core/src/domain/` | Pure rules. No ports, application code or I/O. |
| Use cases and abstract interfaces | `crates/core/src/application/`, `crates/core/src/ports/` | Inject capabilities through ports. Keep `pr00fview-core` dependency-free, including tests. |
| Parsing, filesystem, Aeneas and Lean execution | `crates/adapters/` | The package is `verify-core`. Preserve its public Rust paths unless a migration is explicit. No GPUI. |
| Startup, CLI and presentation | `crates/app/` | Wire concrete adapters in `main.rs`. Render review data in `src/ui/`; do not parse files or run verification there. |

Use the existing Cargo workspace and inherited version. Prefer a module over a new crate unless the change needs a separate dependency boundary.

To create or change an extension, follow [`skills/pr00fview-extension/SKILL.md`](skills/pr00fview-extension/SKILL.md).

## Protect verification evidence

- A name match is not a proof. A successful process exit alone is not proof evidence. Never turn missing, contradictory or malformed evidence into `Proved`.
- Preserve the original verdict and diagnostics. Check freshness against the current inputs before displaying a verdict as current. A toolchain change requires a new run.
- A domain type with an invariant keeps its fields private. Build it only through constructors that enforce the rule, including when reading it back from disk or the network. Plain data with no rule keeps `pub` fields.
- Use fake backends and disposable inputs by default. Never execute an unfamiliar checkout's scripts just because a file was opened. A temporary staging directory is **not** a sandbox: the toolchain is shared and may write caches.
- Keep blocking work off the GPUI thread. Preserve failure messages and CLI exit codes when refactoring.

## Validate a change

1. Read the affected public API and tests. Reproduce behavior changes with a focused failing test; use preservation checks for refactors.
2. Test incrementally: run only the tests the change affects, e.g. `./flint test --locked -p pr00fview-core` or `./flint test --locked -p verify-core <filter>`, and do not repeat a passing run whose inputs have not changed. Test domain rules with fakes and adapter behavior through public entry points.
3. `make ci` (calls `bash ci/quality.sh`) from the workspace root is required to **publish a release**, not to push into `develop`, where the affected tests are enough whatever the risk. Do not silence a lint, remove an assertion or weaken an architecture rule to make the check pass.
4. For performance claims, run `./flint bench --locked -p verify-core --bench contracts` before and after on the same machine and with the same compiler. Record the toolchain, workload and results; do not compare a debug run with a release run.

The normal suite skips the real Lean fixture. Only run the [opt-in integration check](README.md#contract-verification-verify) with a trusted, explicitly authorized checkout. Report skipped checks and their reasons separately from passing tests.

Keep behavior, regression tests and relevant documentation together. Call out changes to public contracts, dependencies or trust assumptions. Do not publish, merge or change a release version as a side effect of unrelated work.
