# proofview

GPUI app for human review of AI-written Rust: shows each function next to the
Lean (Aeneas) theorems that state its contract.

- `crates/verify-core`: UI-free parsing and fn↔theorem linking (tested).
- `crates/app`: GPUI spike (read-only code view + contract panel).

Run the spike against the liquid-sim fixture:

    cargo run -p proofview -- ../bevy/src/sim/grid_index.rs ../bevy/verification/GridBounds.lean grid_index

## Contract verification (`verify`)

`verify::check` runs the liquid-sim Aeneas/Lean check on a snapshot of its inputs and grades every theorem in `GridBounds.lean`.

### Quick path

1. `cargo test -p verify-core`: offline suite with a fake checkout (no Lean needed).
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

### Limits

- Checks the declared contract against the pinned toolchain. It does not check that the contract is sufficient or that the T1 link is semantically correct.
- Changes to the toolchain in `.aeneas` are not detected. Re-run after them.
- Lake and other tools may write caches into the trusted `.aeneas` directory (`XDG_CACHE_HOME`, `CARGO_HOME`, `.lake`).
- No timeout is applied. A hung check holds its worker thread, not the caller.
- Unix only (the staging uses a symlink).

### Checklist for reviewers

- [ ] `Proved` appears only with the admitted axioms.
- [ ] Editing any of the four inputs turns the verdict into `Stale`.
- [ ] The fixture test passes with `PROOFVIEW_FIXTURE_ROOT` set.
