# Token and context statistics in the integrated agent chat

Branch feat/token-stats. Delivery: ask-on-risk; no merge or push. Tests: `./flint test --locked -p <package>` through the Pr00fview command queue.

## Specs

S1 The usage bar under the composer (used() in crates/app/src/ui/terminals/agent_view.rs) shows the last turn's input and output separately, e.g. "Context [meter] 51%  ↑ 101 840  ↓ 1 233  $0.42  5h [meter]". Up arrow = everything sent, cache included; down arrow = the model's answer.
S2 Clicking the context group opens a popover (close on Escape and outside click, reachable by keyboard): model, used / window and percent, a segmented context bar.
S3 A table with columns "Last turn" and "Session": input (uncached), cache read, cache write, output, plus reasoning where reported. Right-aligned monospace numbers, no nested cards.
S4 Harness breakdown (system prompt, tools, MCP, memory files, skills: one row each, with a Harness subtotal and its percent of the window), conversation and free space. Claude Code only, via the stream-json control request get_context_usage (verify the real response shape live with the installed claude CLI without spending model turns if possible, and record it). Codex and Pi say the agent does not report a breakdown.
S5 Tokens remaining until compaction. Limit = the Pr00fview autocompact policy in effect (chat_limit / Autocompact::tokens) when it compacts; otherwise the agent's own threshold if it reports it, or profile::native_tokens marked with "≈"; otherwise say it is not reported. Never negative. Also show the limit itself.
S6 Never estimate or invent a figure: what an agent does not report is absent or said to be unreported. Keep auto-compaction behaviour unchanged (Usage.context keeps its current meaning).

## Verified data shapes (2027-01-01, no model turns spent)

- Claude Code 2.1.357, `get_context_usage` control request answers `{totalTokens, maxTokens, rawMaxTokens, percentage, autoCompactThreshold, isAutoCompactEnabled, autocompactSource, model, categories:[{id,name,tokens,kind,isDeferred?}], mcpTools, memoryFiles, skills, agents, messageBreakdown, apiUsage:null, ...}`. Category ids seen: system_prompt, system_tools, mcp_tools, mcp_instructions, custom_agents, memory_files, skills, messages (kind used, summing to totalTokens), *_deferred (kind deferred, not in context), autocompact_buffer (buffer), free_space (free).
- Codex 0.180.0, 2094 recorded token_count events: total = input + output, cached <= input, reasoning <= output. cacheWriteInputTokens was never non-zero; treated as part of input (as OpenAI's API reports it; assumption).
- Pi (pi-ai 1.8.0): `input` already excludes cacheRead and cacheWrite; get_session_stats returns tokens.{input,output,cacheRead,cacheWrite}.

## Tasks

- T1 (S5, S6) core token types, breakdown and compaction rule; inline; done, 242750a.
- T2 (S1, S3, S4, S6) adapter parsing and service wire; inline; done, 242750a.
- T3 (S1-S5) usage bar and popover; inline; done, 8de112f.

## Log

L1 "Quiero que se puedan separar tokens de entrada y de salida. Y no se si sea posible pero poder hacer click y ver estadisticas del contexto, porcentaje del harness, tokens de entrada y salida, tokens cacheados, etc... Diseñado con impeccable"
L2 "una estadistica de tokens restantes hasta compactar tmb"
- `chat_limit`, `Autocompact` and `profile::native_tokens` are uncommitted in the main checkout, absent here. The policy in effect on this branch is the global percentage; the core rule takes a native figure that the app passes as None until that work lands.
- "Last turn" is the last model response for every agent, as Codex `last` and Pi `message_end` report it.
- 2027-01-01 checks: `./flint test --locked -p pr00fview-core -p verify-core -p pr00fview` passed; `make lint` passed; popover rendered in a headless sway with a fake `claude` replaying the recorded context answer (open by `/tokens`, closed by Escape). Mouse click and outside click not exercised. Codex and Pi not exercised live.
