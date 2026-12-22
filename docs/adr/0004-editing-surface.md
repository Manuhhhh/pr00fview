---
title: 0004 — Editing surface: minimal editor over Zed crates
owner: TBD
sources:
  - crates/app/Cargo.toml
  - odd/tasks/pr00fview-mvp.md
verified: 921e48b
status: draft
---

# 0004. Editing surface: minimal editor over Zed crates

- **Status:** proposed
- **Date:** 2026-12-20
- **Deciders:** TBD
- **Affects:** T6 (editing and re-check on save), project licensing

## Context

S4 allowed reusing Zed's `editor`/`text` crates, subject to a license and build-time spike. Evidence gathered from `zed-industries/zed` (GitHub API, `crates/*/Cargo.toml`):

| Crate | License | Workspace-internal deps |
|---|---|---|
| `editor` | GPL-3.0-or-later | about 100 |
| `text` | GPL-3.0-or-later | 22 |
| `rope`, `language`, `multi_buffer` | GPL-3.0-or-later | not counted |

Pr00fview currently declares no license (`Cargo.toml` has no `license`, no `LICENSE` file). It uses `gpui` 0.2.2 from crates.io.

Not measured: a cold build of Zed's `editor` closure. It was not cloned or compiled; the dependency counts are the only size evidence.

## Decision

Do not depend on Zed's `editor` or `text` crates for T6. Build a minimal editor in `pr00fview-app` on `gpui` plus a small rope or `String` buffer, scoped to what review needs: single-buffer edit, undo, save, and trigger a re-check.

Reasons:

1. Linking GPL-3.0-or-later crates makes the combined work GPL. That is a project-wide licensing decision nobody has made, and it is hard to undo once code depends on it.
2. `editor` pulls roughly 100 internal crates (project, workspace, language, settings, theme). Pr00fview's value is the contract review, not an IDE. The hexagonal rule that `pr00fview-core` stays dependency-free would also be pressured by that closure.
3. T6 needs a narrow surface. A minimal editor can be replaced later; a Zed dependency cannot be removed cheaply.

## Consequences

- T6 owns undo, selection, IME and clipboard through `gpui` input APIs. This is more code than reuse and is the main cost.
- If the owner later accepts GPL-3.0, this decision can be reopened with a measured cold-build comparison.
- No new dependency or license change is introduced by this ADR.

## gpui 0.2.2 input primitives (read from the crate source)

| Need | gpui provides | T6 must build |
|---|---|---|
| IME and text entry | `EntityInputHandler`/`ElementInputHandler`: `selected_text_range`, `marked_text_range`, `replace_text_in_range`, `bounds_for_range` (`src/input.rs`) | Buffer behind those callbacks |
| Clipboard | `ClipboardItem`, `cx.write_to_clipboard` | Copy/cut/paste actions |
| Keys | `actions!` and key dispatch | Keymap |
| Single-line field | `examples/input.rs` (746 lines): move, select, backspace, delete, home/end, marked text | Multi-line: vertical movement, line wrap, scrolling |
| Undo/redo | Not found in the crate (only unrelated hits) | Own history |

Sizing consequence: T6 is a real editor task (multi-line buffer, undo, scrolling, syntax spans), not a small field. Split it before starting: buffer and undo in core or adapters behind a port, then the gpui view.

## Open

- Decider: confirm the no-GPL stance.
