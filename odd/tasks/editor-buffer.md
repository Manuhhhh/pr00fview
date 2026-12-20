# Proofview T6 — minimal editor (buffer, view, save and re-check)
Branch feat/editor-buffer, base d98390f. Parent: odd/tasks/proofview-mvp.md T6. Decision: docs/adr/0004-editing-surface.md (draft).

## Specs
- S1: "visualizar y editar el codigo" — edit the code shown in the review window.
- S2: "Edición + re-chequeo incremental al guardar" — saving an edit triggers a new verification run.
- S3: "Reusar crates de Zed (editor/text)" was the original choice; ADR 0004 proposes a minimal gpui editor instead because those crates are GPL-3.0-or-later. Owner confirmation pending; no Zed crate is added.
- S4: Core stays dependency-free (AGENTS.md). The buffer is pure domain: no I/O, no gpui.
- S5: Edits never change a displayed verdict silently: after an edit the current verdict is stale until re-checked (existing freshness rule).

## Tasks
- [x] T6a (S1, S4): `domain::buffer`: multi-line text buffer with cursor/selection, insert, delete, line/column movement, undo/redo; pure tests, RED first · inline · Risk: none · commit feat(core) buffer
- [ ] T6b (S1, S5): gpui editable view over the buffer: `EntityInputHandler`, clipboard, keys, scroll, highlight spans · worker · Risk: none
- [ ] T6c (S2, S5): save through a files port and re-run `check`; verdict shows stale until the new run · worker · Risk: item 1 (writes user files)

## Log
- L1: "Dale" — build T6 split as buffer + undo first, then the view, then save and re-check (proposed in the previous turn after measuring gpui 0.2.2 input primitives).
- L2: T6 original ask, parent S1/S4 in proofview-mvp.md: "visualizar y editar el codigo"; "Reusar crates de Zed (editor/text)" subject to the spike; the spike recommends a minimal editor.
- L3: T6a done: `domain::buffer` + `crates/core/tests/buffer.rs` (13 tests, RED = module missing, then GREEN). `ci/quality.sh` passes. New module only; no existing code changed. Edits are undone one at a time (no coalescing yet; T6b may add typing coalescing). Risk: none.
