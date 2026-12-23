Objective: Claude Code connects to Pr00fview through `/ide`. Status: plan only, nothing implemented or authorized yet. Proposed branch: feature/claude-ide from develop, after stack-extensions is committed.
Delivery: ask-on-risk. Runner: make test while iterating, make ci before push. Protocol: unofficial, https://github.com/coder/claudecode.nvim/blob/main/PROTOCOL.md (reverse engineered; may change with any Claude Code release).

## Specs

Requested: "Podremos agregar integracion para este ide?" and "como seria toda esta integracion". Every requirement below is a proposed assumption until the user accepts it.

- S1 Discovery: each window writes `~/.claude/ide/<port>.lock` with `pid`, `workspaceFolders`, `ideName` ("Pr00fview"), `transport` ("ws") and `authToken`. The file is readable by the owner only, is removed on close, and follows the window's workspace folder.
- S2 Transport and security: WebSocket, JSON-RPC 2.0 (MCP), bound to `127.0.0.1` only, random port. The upgrade is rejected unless `x-claude-code-ide-authorization` matches the token. The token is 128 random bits and never appears in logs.
- S3 Handshake: `initialize`, `tools/list`, `tools/call` and `ide_connected` are handled; unknown requests get a JSON-RPC error. A malformed or oversized message never crashes or blocks the window.
- S4 Context: `selection_changed` follows the editor's selection and active file; `getCurrentSelection`, `getLatestSelection`, `getOpenEditors`, `getWorkspaceFolders`, `checkDocumentDirty` and `saveDocument` answer from the editor's real state, unsaved drafts included.
- S5 Open: `openFile` opens the file in the window and selects the requested text. Paths outside the workspace folders are refused.
- S6 Diagnostics: `getDiagnostics` returns the language server findings (Lean, rust-analyzer, TypeScript). A contract verdict is never reported as a diagnostic unless it is current; a stale or missing verdict is never reported as proved.
- S7 Diffs: `openDiff` shows the proposal in the diff view with accept and reject, and answers `FILE_SAVED` or `DIFF_REJECTED`; `close_tab` and `closeAllDiffTabs` close them. Nothing is written without the user's accept.
- S8 Integrated terminal: a shell started from a window connects to that window (`CLAUDE_CODE_SSE_PORT`, `ENABLE_IDE_INTEGRATION=true`).
- S9 Control: the integration is a native extension that can be switched off. Off means no socket and no lock file. The window shows whether Claude Code is connected.
- S10 Send to Claude: a command sends the current file and lines as `at_mentioned`.

Out of scope: `executeCode` (Jupyter only), remote connections, other agents.

## Layers

- core: ports and pure message types; stays dependency-free.
- adapters: WebSocket server, lock file, JSON-RPC.
- app: wiring in `main.rs`, editor state, diff view, status. No blocking work on the GPUI thread.

## Tasks

- T1 S1 S2 S3 server, lock file and handshake; check with a real `claude` and `/ide`. Inline. Pending. Risk: item 2.
- T2 S4 S5 selection, editor tools and openFile. Inline. Pending. Risk: item 2.
- T3 S9 S10 extension switch, connection status, send command. Inline. Pending. Risk: item 2.
- T4 S6 diagnostics. Inline. Pending. Risk: none.
- T5 S7 diffs with accept and reject. Inline. Pending. Risk: item 2.
- T6 S8 terminal environment. Inline. Pending. Risk: item 3.

T1 to T3 are the first usable version: the user types `/ide` and picks Pr00fview. T4 to T6 can ship separately.

## Open points

- WebSocket crate or a minimal server of our own. It would be a new dependency of `verify-core`; verify current versions before choosing.
- T6: terminals run in a shared background service and `Command::Launch` carries only `tab` and `cwd`. Passing the port changes the wire format, so a service still running from the old version would be incompatible.
- Unverified: the `initialize` response is not described in the protocol notes; confirm it against a real client in T1.
- Unverified: that `/ide` lists a lock file from an editor without the environment variables. T1 proves or disproves it; if it fails, T6 moves to the first version.

## Log

- L1 (2026-12-22): "Podremos agregar integracion para este ide?"
- L2 (2026-12-22): "redactemos en odd como seria toda esta integracion"
