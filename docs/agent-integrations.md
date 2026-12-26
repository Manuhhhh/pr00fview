# Coding agent integrations

Research and implementation notes. See [Integrated agents](../README.md#integrated-agents) for setup. Question: what would native support for Claude Code, Codex, Pi, Antigravity (`agy`) and OpenCode give Pr00fview over running them in a terminal, and how should it be built? Checked on 2026-12-25; these tools change weekly, so check again before building.

## How to read the claims

| Mark | Meaning |
| --- | --- |
| **L** | Seen on this machine: `--version`, `--help`, file contents or this repository. No login, no prompt, no configuration change. |
| **D** | Read in the linked official page. Pages were read through a fetch tool that may summarize long ones: re-read the source before relying on exact names. |
| **S** | Only from that tool's summary of a truncated page. |
| **?** | Not verified. |

Installed (**L**): Claude Code 2.1.357, Codex 0.180.0, Pi 1.11.0, OpenCode 2.6.7. `agy` is **not installed** (the Omarchy repository offers 1.6.3), so nothing about it was checked locally.

## Current implementation

The terminal service starts the installed CLI in both modes. Native chat uses Codex app-server, Claude Code stream-json and Pi RPC. OpenCode and Antigravity use ACP directly. No external adapter, SDK or package download is required. See [Integrated profiles](#integrated-profiles) for compatibility and the limits of the protocol probes.

## What Pr00fview already has

Native support is not the first way to get these (**L**, [README](../README.md#coding-agents)):

- **Turn state** (working, waiting, done, error) from OSC 7501, the Program Status Protocol. OpenCode reported a whole turn, `agy` and Pi reported a state. Claude Code documents it since 2.1.295 ([terminal setup](https://code.claude.com/docs/en/terminal-config), **D**). The Codex binary contains the sequence, but no state has been seen from it (**?**).
- **Sending a task without typing it**: `--agents spawn`, notes and `--agents send`.
- **Reports** from workers: `--agents report` and `wait`.

What the terminal does not give: permission requests as native controls, messages and tool calls as data, per-turn diffs, and usage or cost.

## Interfaces by agent

| | Claude Code | Codex | Pi | Antigravity | OpenCode |
| --- | --- | --- | --- | --- | --- |
| Own programmatic interface | `-p` with `stream-json` in and out | `app-server`, JSON-RPC | `--mode rpc`, JSONL | `-p` with `stream-json` | HTTP server with OpenAPI |
| SDK | TypeScript, Python | TypeScript, Python | TypeScript | Python | TypeScript |
| JSON events, one shot | `--output-format stream-json` | `exec --json` | `--mode json` | `--output-format stream-json` | `run --format json` |
| Hooks | Yes, can answer permissions | Yes, can answer permissions | Extensions can block a tool | `PreToolUse` can allow or deny | Plugins |
| ACP | Adapter | Adapter | Community adapter | Native, `agy acp` | Native, `opencode acp` |
| Asks permission | Yes | Yes | No built-in system | Yes; headless denies | Yes, by its configuration |

### Claude Code

- The [Agent SDK](https://code.claude.com/docs/en/agent-sdk/overview) is TypeScript and Python and runs the Claude Code binary; other languages are told to run `claude -p` (**D**).
- `--input-format stream-json`, `--output-format stream-json`, `--permission-prompts host` (**L**) and [`--permission-prompt-tool`](https://code.claude.com/docs/en/cli-reference) (**D**). The control messages on stdin have no stable specification that we found. The integration follows the [SDK control protocol](https://github.com/anthropics/claude-agent-sdk-python/blob/main/src/claude_agent_sdk/_internal/query.py). Recheck it on upgrades.
- [Hooks](https://code.claude.com/docs/en/hooks): `UserPromptSubmit`, `Stop`, `PermissionRequest` and `Notification`, run as commands or HTTP calls (**D**); `PermissionRequest` answers with `hookSpecificOutput.decision.behavior` (**S**). `--settings` can load a file or JSON for one session (**?** that hooks given this way run without further trust).
- [Headless output](https://code.claude.com/docs/en/headless) has `total_cost_usd`, described as a client-side estimate (**D**). No diff field found (**?**).
- ACP: [claude-agent-acp](https://github.com/agentclientprotocol/claude-agent-acp), an npm adapter over the Agent SDK (**D**).

### Codex

- [App server](https://learn.chatgpt.com/docs/app-server) ([README](https://github.com/openai/codex/blob/main/codex-rs/app-server/README.md)): JSON-RPC over stdio or a Unix socket; threads, turns, `turn/interrupt`, approval requests, `turn/diff/updated` with a unified diff and `thread/tokenUsage/updated` (**D**; the method names are also in the installed binary, **L**). WebSocket is called experimental and unsupported (**S**).
- `codex --help` marks `app-server` **experimental** (**L**). `generate-ts` and `generate-json-schema` produce a schema for the installed version only.
- `codex --remote unix://…` attaches its own screen to an app server (**L**). Whether a second client can watch the same thread and answer its approvals was not tried (**?**). If it can, Pr00fview could add native controls without replacing Codex's screen.
- [SDKs](https://learn.chatgpt.com/docs/codex-sdk) in TypeScript and Python (**D**); [`exec --json`](https://learn.chatgpt.com/docs/non-interactive-mode) and [hooks](https://learn.chatgpt.com/docs/hooks), where `PermissionRequest` can allow, deny or leave the normal prompt (**S**).
- ACP: [codex-acp](https://github.com/agentclientprotocol/codex-acp), which starts the app server (**D**). Native ACP not found (**?**).

### Pi

- [RPC mode](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/rpc.md): `prompt`, `steer`, `abort`, `get_state`, `get_session_stats` (tokens and cost); wait for `agent_settled`, not `agent_end` (**D**).
- It [has no built-in permission system](https://github.com/earendil-works/pi/blob/main/README.md). An extension has to stop `tool_call` and ask with `extension_ui_request`, so native permissions would need a Pr00fview extension (**D**).
- SDK in TypeScript only ([sdk.md](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/sdk.md)); no diff event found (**?**).
- ACP: [pi-acp](https://github.com/svkozak/pi-acp), a community adapter that calls itself MVP-style, emits diffs for edits and does not document a permission flow for tool calls (**D**).

### Antigravity

- [Headless mode](https://antigravity.google/docs/cli/headless/): `-p` with `json` or `stream-json` output and input. It cannot ask: an action that needs approval is denied, and the run still exits 0 (**D**).
- [Hooks](https://antigravity.google/docs/hooks/): `PreToolUse` can allow or deny. A user or workspace hook that fails **lets the call through** (**D**), so a hook is not a safety gate.
- [`agy acp`](https://antigravity.google/docs/ide/extensions/acp/) is a native ACP server (**D**). Python SDK: [antigravity-sdk-python](https://github.com/google-antigravity) (**D**).

### OpenCode

- [`opencode acp`](https://opencode.ai/docs/acp): ACP version 1 over stdio, no network port, one prompt at a time per session, sessions can be loaded (**D**; the command exists, **L**).
- [HTTP server](https://opencode.ai/docs/server), labelled experimental: sessions, prompts, permission replies, per-turn diffs, usage, pairing for access (**D**). Its screen normally connects to a background service (`--server`, `--standalone`, **L**).
- [TypeScript SDK](https://opencode.ai/docs/sdk), [plugins](https://opencode.ai/docs/build/plugins/server) and `run --format json` (**L**). The pages read are for v2 and do not say which release.

## Authentication and subscriptions

The rule that keeps Pr00fview out of trouble: **run the binary the user installed, with the sign-in they already made. Never ask for, read, store or forward a token.**

- **Claude.** Third parties may not offer claude.ai login or handle its credentials; a user may sign in to the unmodified Claude Code binary with their own subscription ([legal page](https://code.claude.com/docs/en/legal-and-compliance), **D**). The [SDK overview](https://code.claude.com/docs/en/agent-sdk/overview) also says third parties may not offer "rate limits" for agents built on the Agent SDK unless approved, while a [support article](https://support.claude.com/en/articles/15036540-use-the-claude-agent-sdk-with-your-claude-plan) says `claude -p` and third-party app usage still draw from subscription limits (**D**). Neither mentions ACP. **Open question for Anthropic** before shipping the adapter with subscriptions.
- **Codex.** ChatGPT sign-in uses the plan, an API key is billed per use ([auth](https://learn.chatgpt.com/docs/auth), **S**). OpenAI documents [apps using a ChatGPT plan through the app server](https://developers.openai.com/siwc/token-sharing-open-source/codex-app-server) (**D**); its registration and terms were not read (**?**). `clientInfo.name` identifies the client.
- **Antigravity.** The [terms](https://antigravity.google/terms), section 6, forbid using its OAuth tokens in third-party software and allow "wrapping it with a third-party user interface (e.g., via agent client protocol)" and headless mode (**D**).
- **Pi.** Signs in to several subscriptions or API keys itself; Claude Pro/Max is not in its [subscription list](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/subscriptions.md) (**D**). Each provider's terms apply.
- **OpenCode.** Its own [providers](https://opencode.ai/docs/providers): ChatGPT plans, and a "Claude Agent" provider that runs the local Claude Code (**D**). Whether Anthropic accepts that is **?**.

## Reaching it from Rust

| Route | How | Cost |
| --- | --- | --- |
| ACP | [`agent-client-protocol`](https://crates.io/crates/agent-client-protocol) 5.10.0, Apache-2.0, Rust 1.88 or newer (**L**, `cargo info`); the workspace pins 1.100.1 | No Tokio. Used for OpenCode and Antigravity. |
| Codex app server | JSON lines on a child process, types written by hand or from its schema | `serde_json` is enough. |
| Pi RPC, `stream-json` | JSON lines on a child process | One parser each. |
| OpenCode HTTP | HTTP client and event stream | A moving, experimental API. |
| SDKs | TypeScript or Python sidecar | A second runtime to ship. Not recommended. |

The crate turns on `preserve_order` in `serde_json` (**L**, its manifest). The `pr00fview` binary already had it on through `gpui` (**L**, `flint tree`), so adding the crate changes nothing it writes; `verify-core` tested on its own now keeps insertion order too, and its tests pass.

The Claude Code, Codex and Pi adapters are available as npm packages. Some also ship standalone executables. They run with the user's permissions. Pr00fview should not download them by itself.

## Alternatives

| Architecture | Gains | Loses |
| --- | --- | --- |
| **ACP sessions** | Permissions, tool calls, diffs and prompts as data from one client. Other ACP agents come almost free. | The agent's own screen and some of its features. Adapters lag behind their agents. |
| Side channel per agent (hooks, plugins, extensions), terminal kept | The agent's screen stays; native permission buttons on top. | Five integrations in four languages, installed into each agent's configuration. No shared model. |
| Each agent's own protocol | Everything each one offers. | Five clients to keep up with, some experimental or undocumented. |

ACP gives ([tool calls](https://agentclientprotocol.com/protocol/v1/tool-calls), **D**): `session/update`, `session/request_permission`, diffs as `path`, `oldText` and `newText`, and [context use with optional cumulative cost](https://agentclientprotocol.com/announcements/session-usage-stabilized) (stable). Version 1 is stable; version 2 is in preview. All of it is optional for each agent: show what arrives, never fill in what does not.

## Shape in this repository

| Layer | What goes there |
| --- | --- |
| `pr00fview-core` | Session states, permission request and answer, and a port for a session. No JSON, no processes. |
| `verify-core` | The ACP client, native protocols and process supervision. The terminal service owns the process, so a session outlives its window like a terminal does. |
| `crates/app` | The session view and its buttons. No protocol parsing, nothing blocking on the GPUI thread. |

Rules that do not change:

- What an agent says, its diffs and its "tests passed" included, is **not proof evidence**. Git stays the source of the changes shown for review.
- Permissions are answered by the user. No automatic approval, and no answer means no.
- Opening a folder starts nothing. Starting an agent is an explicit action.

## First slice

OpenCode, because it is installed, speaks ACP itself and needs no adapter.

1. Start `opencode acp` in a chosen worktree; `initialize`, a new session.
2. A prompt box sends the task.
3. A list shows messages and tool calls; the existing activity marks show the turn.
4. A permission request shows its options as buttons; **Stop** cancels the turn.

Tests run against a fake ACP agent. Pr00fview advertises no file system or terminal capability, so it runs nothing on the agent's behalf. Out of scope: history, diffs, cost, other agents.

**Built** on 2026-12-26. One real session with OpenCode 2.6.7 and the author's configuration, in a disposable repository, **wrote the file without asking**: no `session/request_permission` arrived (**L**). The buttons therefore appear only with a configuration that asks, and the README and the session view say so. That path was exercised only against a fake agent.

## Integrated profiles

The service owns each child process, its environment and its working directory. A native session uses one process for multiple turns. The same conversation model receives text, tools, permission requests, withdrawals, errors and end-of-turn events from all providers.

- Codex starts an ephemeral thread with on-request user review and workspace writes. Command and file approvals apply once. Extra permissions apply only to the turn. File approvals need a complete visible patch.
- Claude Code uses print mode and a bidirectional JSON stream. The CLI skips interactive workspace trust confirmation. Use only trusted projects. A tool approval applies to the displayed input once. Unsupported control requests receive an error.
- Pi uses RPC without a session file. A prompt acknowledgment starts a turn. Settlement ends it after any retries. Pi extensions can ask for confirmation but ordinary tools do not require permission by default.
- Native startup has a 60-second timeout and an interrupted turn has 15 seconds to settle. Normal turns have no time limit. Protocol errors end the chat and keep diagnostics.

The service advertises native profiles in `native_agents`. Older services that only know the adapter names do not receive the native launch request or its prompt. The old `-acp` preference suffix stays readable. The legacy `start` and stored `integrated: true` still mean OpenCode. The first prompt is sent once after the session is ready and is never part of the saved tab list.

Local probes initialized Codex 0.180.0, Claude Code 2.1.357 and Pi 1.11.0 without a model prompt. Fake programs exercise launch, first prompt, multiple turns, permissions and cancellation. Claude Code chat is separate from the proposed Claude `/ide` bridge.

## Not verified

- Signed-in behavior beyond the OpenCode trial above.
- Everything about `agy` on this machine.
- The adapters: none was installed or run.
- Whether two clients can share a Codex thread or an OpenCode session.
- Anthropic's position on ACP clients with a Claude subscription.
- The full ACP schemas for starting and prompting a session.
