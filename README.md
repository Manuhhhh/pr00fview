# proofview

GPUI app for human review of AI-written Rust: shows each function next to the
Lean (Aeneas) theorems that state its contract.

- `crates/core` (`proofview-core`): dependency-free domain rules, ports and use cases, tested with fakes.
- `crates/adapters` (package `verify-core`): Rust and Lean scanners, the Aeneas/Lean check runner and the filesystem.
- `crates/app` (`proofview`): composition root, CLI, and the GPUI review window in `src/ui/`.

Dependencies point inward: `app` → `core`, `adapters`; `adapters` → `core`; `core` → nothing. Check with `cargo tree -p proofview-core`.

Run the spike against the liquid-sim fixture:

    cargo run -p proofview -- ../bevy/src/sim/grid_index.rs ../bevy/verification/GridBounds.lean grid_index

## Contract verification (`verify`)

`verify::check` runs the liquid-sim Aeneas/Lean check on a snapshot of its inputs and grades every theorem in `GridBounds.lean`.

### Quick path

1. `cargo test -p proofview-core -p verify-core`: offline suites with fakes and a fake checkout (no Lean needed).
2. `PROOFVIEW_FIXTURE_ROOT=../bevy cargo test -p verify-core --test verify -- --ignored`: real fixture, needs the pinned toolchain in `../bevy/.aeneas`.

### Status per theorem

| Status | Meaning |
|--------|---------|
| Proved | `check.sh` succeeded and `#print axioms` lists only `propext`, `Classical.choice`, `Quot.sound` (or none). |
| HasSorry | `sorryAx` appears among the transitive axioms. |
| Failed | `check.sh` failed or was killed, no evidence was printed, evidence is ambiguous (several lines for one theorem) or not Lean's exact whole-line format, a foreign axiom appeared, or the name is not a simple Lean identifier. Diagnostics are kept. |
| Stale | A snapshotted input is missing or differs from the checkout at query time (`Run::verdicts_at`). |

### How a run is isolated

- Inputs are read once into memory: `src/sim/grid_index.rs`, `verification/{check,extract}.sh`, `verification/GridBounds.lean`.
- They are staged in a fresh `proofview-verify-*` temp directory with `.aeneas` symlinked to the trusted toolchain. The directory is removed after the run.
- Only the staged `GridBounds.lean` gets appended `#print axioms` lines. The checkout is not modified.
- Staging and process start are serialized inside the process, which avoids `ETXTBSY` between concurrent runs.

### Opt-in result cache

`verify::check_blocking_cached(project, timeout)` and async `verify::check_cached(project, timeout)` behave like `check_blocking_with` / `check_with`, but reuse a stored whole-run result when nothing it depends on changed. The existing functions never read or write the cache. `Run::cache_outcome()` reports `Hit`, `Miss` or `Disabled(reason)` (an uncached run reports `Disabled("cache not requested")`).

- **Location:** `<project>/.proofview/cache/<key>.v1`, one file per key, written to a temp file in the same directory and renamed into place. The directories are created on demand with mode 0700 and are never followed through a symlink, neither to read nor to write (a symlinked `.proofview` disables the cache for that run). Add `.proofview/` to the project's ignore file.
- **Key:** SHA-256 over a versioned, length-prefixed encoding of a trust-policy version, the toolchain fingerprint, and the path and bytes of the four inputs in order. The key is computed from exactly the bytes the check runs on.
- **Toolchain fingerprint:** the content of `.aeneas/bin/{aeneas,charon,charon-driver,rust-toolchain}` plus the sorted names of the top-level entries of `.aeneas`. If any of those files cannot be read the cache is `Disabled` for that run: nothing is read or written and the check runs.
- **What is stored:** only complete runs (no `diagnostics.error`, exit code 0): verdicts and diagnostics. Timeouts, process failures, signals, snapshot failures and `Stale` verdicts are never stored.
- **A hit** returns the stored verdicts and diagnostics without running `check.sh`; freshness is judged against the current inputs, so `verdicts_at` still turns `Stale` when an input changes later.
- **Damaged entries** (truncated, bad checksum, other version or key, unknown status, axioms outside the grammar, a verdict that contradicts the grading rule, e.g. `Proved` with `sorryAx`, or stored theorem names that differ from the spec's theorems in order) are a miss and are overwritten. A cache that cannot be read or written never fails the run.
- **Not covered (trust assumption):** the Lean libraries and mathlib under `.aeneas` are not hashed, so changing them without changing the files above or the top-level names is not detected. The fingerprint is taken before the check starts; the toolchain is shared and not snapshotted. The checksum detects damage, not forgery: whoever can write `.proofview/cache` is trusted like the checkout.
- **Clear the cache** by deleting `.proofview/cache`.

### Limits

- Checks the declared contract against the pinned toolchain. It does not check that the contract is sufficient or that the T1 link is semantically correct.
- Uncached runs do not detect changes to the toolchain in `.aeneas`; re-run after them. Cached runs detect changes to the files listed above only.
- Lake and other tools may write caches into the trusted `.aeneas` directory (`XDG_CACHE_HOME`, `CARGO_HOME`, `.lake`).
- No timeout is applied by default; `check_with` and `check_blocking_with` take one that kills the check and every process it started, and reports it in `diagnostics.error`. Dropping the `check` future does not stop a running check. A snapshot failure returns no verdicts and sets `diagnostics.error`.
- Unix only (the staging uses a symlink).

### Checklist for reviewers

- [ ] `Proved` appears only with the admitted axioms.
- [ ] Editing any of the four inputs turns the verdict into `Stale`.
- [ ] The fixture test passes with `PROOFVIEW_FIXTURE_ROOT` set.
