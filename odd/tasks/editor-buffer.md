# Proofview T6 — minimal editor (buffer, view, save and re-check)
Branch feat/editor-buffer, base d98390f. Parent: odd/tasks/proofview-mvp.md T6. Decision: docs/adr/0004-editing-surface.md (draft).

## Specs
- S1: "visualizar y editar el codigo" — edit the code shown in the review window.
- S2: "Edición + re-chequeo incremental al guardar" — saving an edit triggers a new verification run.
- S3: "Reusar crates de Zed (editor/text)" was the original choice; ADR 0004 proposes a minimal gpui editor instead because those crates are GPL-3.0-or-later. Owner confirmation pending; no Zed crate is added.
- S4: Core stays dependency-free (AGENTS.md). The buffer is pure domain: no I/O, no gpui.
- S5: Edits never change a displayed verdict silently: after an edit the current verdict is stale until re-checked (existing freshness rule).

- S6: "Modelo de estado del editor (recomendado)" — "Separar borrador, versión persistida y verificada; corregir undo, recarga y verificación concurrente con pruebas."

- S7: "Corregir antes de publicar (recomendado)" — "Limitar el guardado a archivos Rust del workspace, agregar la prueba de regresión, validar y retomar el push a master."

## Tasks
- [x] T6a (S1, S4): `domain::buffer`: multi-line text buffer with cursor/selection, insert, delete, line/column movement, undo/redo; pure tests, RED first · inline · Risk: none · commit feat(core) buffer
- [x] T6b (S1, S5): gpui editable view over the buffer: `EntityInputHandler`, clipboard, keys, scroll, highlight spans · worker · Risk: none · commit 1edd4a3 feat(app) (no highlight spans while editing: plain text)
- [x] T6c (S2, S5): save through a files port; the review reloads so verdicts show stale until the user re-runs with `v` (L7) · worker · Risk: item 1 (writes user files) · commits ac29ba5 feat(core,adapters), d336f4d feat(app)

- [x] T6d (S6, S5): Separate draft, persisted snapshot and verification state · worker · Risk: item 4 (save/verification concurrency) · commits cd51e8b (state), 2ac58c4 (workspace regression), a66bd91 (empty workspace discard notice)

- [x] T6e (S7): Restrict writes to Rust targets within the workspace; preserve explicit Rust file mode · worker · Risk: item 2 (write boundary) · commit d37f0ed

## Log
- L1: "Dale" — build T6 split as buffer + undo first, then the view, then save and re-check (proposed in the previous turn after measuring gpui 0.2.2 input primitives).
- L2: T6 original ask, parent S1/S4 in proofview-mvp.md: "visualizar y editar el codigo"; "Reusar crates de Zed (editor/text)" subject to the spike; the spike recommends a minimal editor.
- L3: T6a done: `domain::buffer` + `crates/core/tests/buffer.rs` (13 tests, RED = module missing, then GREEN). `ci/quality.sh` passes. New module only; no existing code changed. Edits are undone one at a time (no coalescing yet; T6b may add typing coalescing). Risk: none.
- L4: T6b design. Buffer gained move_home/move_end/select_all/select_to (tests added, 16 pass). `crates/app/src/ui/editor.rs` written, NOT yet compiled: gpui `Editor` entity (key context ProofviewEditor, actions, EntityInputHandler, EditorElement painting one ShapedLine per line, mouse select, reveal_cursor via ScrollHandle). Remaining for T6b: `mod editor;` + `editor::bind_keys(cx)` in `run`; ReviewView fields `editor: Option<Entity<Editor>>` and `editing: bool`; key `e` opens edit mode for the current Rust file (new Editor from `review.source`, focus it), `Escape` leaves edit mode and keeps the draft, `e` returns to it; while editing, `ReviewView::on_key` must ignore every key but Escape (so typing c, v, 1-3, e never toggles views); edit mode replaces the source pane (same heading, `modificado` in the detail when `Editor::modified()`); `open_target`/`open_workspace` drop the draft and set `notice` when it was modified; README documents `e`/Esc and the limits (plain text while editing, no wrap, no line numbers, edits are NOT saved until T6c). Nothing is written to disk in T6b.
- L5: T6b done in 1edd4a3. Covers S1 (edit in the window) and S5 only in the sense that nothing is written and verdicts are untouched; staleness after a save is T6c. Visual check done with gentle-screen (typing, Backspace, Enter, arrows, shift-selection, ctrl-z, Esc/e, scroll). The footer shows `notice` when a draft is discarded. `ci/quality.sh` stops at `cargo fmt --check` on crates/core/tests/buffer.rs (T6a, outside T6b surface).
- L6: Slice boundaries on feat/editor-buffer (no push): core buffer 9e9cc2d+902ef66+57c2162 (~480 lines incl. tests), app editor view 1edd4a3+f9fcb90 (~800 lines, mostly editor.rs). Deliver as two chained slices (core, then app) if published. Unverified in T6b: mouse selection, clipboard, IME, redo keys, auto-scroll while typing.
- L7: "dale" — T6c decisions (user approved the proposal): saving refuses when the file on disk differs from what the editor opened (report, never overwrite); write is atomic (temp file in the same directory, fsync, rename), keeps permissions, refuses a symlink target and any path outside the open workspace's Rust files; after a successful save the review reloads from disk, so every verdict turns Stale through the existing freshness rule, and the user re-runs with `v` (verification stays manual, never automatic). Key: ctrl-s (cmd-s) while editing; footer notice "Guardado" / the refusal reason; `modificado` clears. Core: port `FileWriter`, use case `save_file(files, path, opened, edited)` with `SaveError::{ChangedOnDisk, Unreadable, Write}`; adapter implements the atomic write. Risk: item 1 (writes user files) — independent verification required.
- L8: "Revisa el WIP" → "Dale" → "Modelo de estado del editor (recomendado)". Only editor state; no changes to filesystem write policy or external write race.
- L9: T6d slice: cd51e8b through 2ac58c4, separate from T6a–c. Independent disposable-file probe: verify A, save B, save A, reopen, verify manually. Reopen returned Proved on cd51e8b; 2ac58c4 kept Stale until manual verification. Quality: 223 passed; real Lean fixture skipped.
- L10: "Mergea a master y pushea" → "Corregir antes de publicar (recomendado)". Fix before publishing: discovery followed a linked src directory outside the workspace and explicit mode accepted proof.lean for writing.
- L11: d37f0ed (T6e slice) passed 9 save tests and three independent disposable probes including both refusals with byte-identical files. Concurrent directory replacement remains outside this check.
