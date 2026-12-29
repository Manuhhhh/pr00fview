# debt-4: structure
Split oversized modules without changing behavior. Base: develop 1ef0a8d. Tests: `./flint test` through the Pr00fview command queue. Delivery: one branch per task, merged into develop.

## Specs
- S1: "vamos con debt-4": complete tasks 180-190 of the Pr00fview batch `debt-4-structure`, as titled there.
- S2: Refactors preserve behavior and public Rust paths of `verify-core`; AGENTS.md layer boundaries hold. No assertion, lint or test is removed.

## Tasks
Route: one Pr00fview worker per task. Waves keep edit surfaces disjoint.
- Wave 1: 181 (core + terminal service), 182 (main.rs, agents.rs), 183 (editor.rs), 184 (surface.rs), 185 (agent_view.rs)
- Wave 2: 180 (ReviewSession)
- Wave 3: 186 (ui/mod.rs modals and tests), then 188 (theorem rules to core), then 187 (popup helper)
- Wave 4: 189 (gated fakes), then 190 (split test files)

## Log
- L1 (2026-12-29): "vamos con debt-4"
- Assumption: the order of waves 2-4 is ours; it may run in parallel once surfaces prove disjoint.
- `feat/keybinds` and `feat/task-details` worktrees hold uncommitted work; leave them untouched.
- 2026-12-29: user authorized merging verified branches into develop ("Te autorizo"). Wave 1 merged: 181 (cc2a007, independent verifier passed; RDD off), 182 (e164468), 183 (1a7bcb4), 184 (d0f3a30), 185 (f1fcbe6). Task 180 started.
- Already failing on develop: architecture::ui_does_not_touch_the_filesystem_processes_adapters_or_verification (ui/execution/tests.rs, from 556cfa3); tracked as task 202.
- 2026-12-29: task 180 merged (737885f, independent verifier passed). Task 186 started.
- 2026-12-29: tasks 186 (cff4edd), 188 (3741956), 187 (9881ed1), 202 (9f41967), 190 (f079b07) merged. Final run of pr00fview, pr00fview-core and verify-core: exit 0, no failures, 12 ignored.
- 189 partial (1a327a8): 7 sleeps replaced by gates; fixed step pauses in the UI harnesses remain. Task left open.
- Not checked: Windows tests, popup placement by eye, make ci.
- 2026-12-29: user approved finishing 189 ("dale"). Merged fb70263 (navigation, partial), 22e7857 (lsp), editor and session harness (dac2e6b..ff2267c), then `style: apply rustfmt` (9e7ad41). Final pr00fview, pr00fview-core, verify-core tests and lint pass.
- 189 remaining: fixed step pauses of git_tests run() (400 ms), worktrees_tests run (350 ms) and notes_tests run_with (150 ms). Needs a decision: per-step predicates, or a cfg(test) idle signal.
- 2026-12-29: user closed 189 ("Cerralo"): the three harness pauses stay; if one turns flaky, convert that file to per-step predicates.
