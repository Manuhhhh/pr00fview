---
title: 0005 — One module per operating system
owner: TBD
sources:
  - crates/adapters/src/platform.rs
  - crates/adapters/src/platform/unix.rs
  - crates/adapters/src/platform/windows.rs
  - crates/adapters/src/terminal/endpoint/**
  - crates/adapters/src/terminal/pty/**
verified: 5103254
status: draft
---

# 0005. One module per operating system

- **Status:** proposed
- **Date:** 2026-12-24
- **Deciders:** TBD
- **Affects:** `crates/adapters`, every feature that touches files, processes or terminals

## Context

The adapters used Unix calls directly in 27 files: modes, `openat`, `renameat2`, process groups,
sockets and `/proc`. Windows has equivalents for most of them, but not one for one, and some
guarantees need another mechanism.

## Decision

`crates/adapters/src/platform/{unix,windows}.rs` offer the same functions, and the rest of the
adapters call those. Terminals, which share little beyond their protocol, have the same split in
`terminal/endpoint` and `terminal/pty`. Core has no code for a system, only pure rules that know
both ways of writing a path or a command. Public paths of `verify-core` do not change.

| Need | Unix | Windows |
| --- | --- | --- |
| End a program and all it started | Process group | Job object that is closed with its owner. The program starts suspended, or is created inside the job, so nothing escapes first |
| Only the user can read | Mode `0700`/`0600` | Protected access list: the user and SYSTEM |
| Never overwrite on a move | `renameat2(RENAME_NOREPLACE)` | `MoveFileExW` without its replace option |
| Terminals that outlive the window | Socket in a private folder | Named pipe for that user only, refusing other computers; the window checks its owner |
| Replace the running program | Rename over it | Rename it away, put the new one, undo if that fails |
| Start a program | `Command` | `platform::program`: no console, and never one from the current folder |

A guarantee that a system cannot give is an error that says so. It is never weakened silently.

## Consequences

- New processes go through `platform::program`. Shells of a terminal are the exception: its
  environment would reach what the user runs.
- Vitest and TLA-ts do not run on Windows: npm starts them through a script, and what it will run
  cannot be pinned or kept from changing. An installed extension can run them.
- The Lean check is a shell script and stays on Unix.
- A change to files, processes or terminals has to be tried on both systems.

## Rejected

- `alacritty_terminal`'s own Windows pseudoterminal: it panics on failure, loads `conpty.dll` from
  the search path, leaks handles and does not put the shell in a job.
- One trait per capability, chosen at run time: each build has only one implementation.
