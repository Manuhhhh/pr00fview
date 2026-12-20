---
title: 0004 — Editing surface: minimal editor over Zed crates
owner: TBD
sources:
  - crates/app/Cargo.toml
  - odd/tasks/proofview-mvp.md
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

Proofview currently declares no license (`Cargo.toml` has no `license`, no `LICENSE` file). It uses `gpui` 0.2.2 from crates.io.

Not measured: a cold build of Zed's `editor` closure. It was not cloned or compiled; the dependency counts are the only size evidence.

## Decision

Do not depend on Zed's `editor` or `text` crates for T6. Build a minimal editor in `proofview-app` on `gpui` plus a small rope or `String` buffer, scoped to what review needs: single-buffer edit, undo, save, and trigger a re-check.

Reasons:

1. Linking GPL-3.0-or-later crates makes the combined work GPL. That is a project-wide licensing decision nobody has made, and it is hard to undo once code depends on it.
2. `editor` pulls roughly 100 internal crates (project, workspace, language, settings, theme). Proofview's value is the contract review, not an IDE. The hexagonal rule that `proofview-core` stays dependency-free would also be pressured by that closure.
3. T6 needs a narrow surface. A minimal editor can be replaced later; a Zed dependency cannot be removed cheaply.

## Consequences

- T6 owns undo, selection, IME and clipboard through `gpui` input APIs. This is more code than reuse and is the main cost.
- If the owner later accepts GPL-3.0, this decision can be reopened with a measured cold-build comparison.
- No new dependency or license change is introduced by this ADR.

## Open

- Decider: confirm the no-GPL stance.
- Measure `gpui` text-input primitives against T6 needs before sizing T6.
