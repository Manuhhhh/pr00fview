# Usage limits of the agents' accounts

Objective: see how much of the limits of an agent's account is used and when they reset, without handling its credentials. Status: plan only, nothing implemented or authorized. Order: 6 of 6; independent of the others. Proposed branch: `feature/usage-limits` from `develop`.
Delivery: ask-on-risk. Runner: focused `./flint test --locked -p <crate> <filter>` while iterating, `make ci` before publishing.

## Specs

Requested: "Redacta en odd todo lo que agregarías." The proposal it refers to: "Más adelante sumaría [...] el uso de los límites de cada cuenta." Everything else below is a proposed assumption until the user accepts it.

- S1 Shown: for each agent with a source, the percentage used of each window the source gives, when it resets and how old the figure is.
- S2 No credentials: Pr00fview does not read, store or send the token or cookies of any agent, and makes no request in its name. Only what the agent itself gives locally is used.
- S3 Unknown is unknown: without a source, or with one that is old or unreadable, it says **No data**. Never 0 %, never an estimate.
- S4 Choice: off by default, one switch per agent. Turning one off undoes whatever was configured for it.
- S5 Foreign configuration: if a source needs a change in the agent's own configuration, the exact change is shown and asked for first. Something the user already has there is kept, or the source is refused.
- S6 Warning: from 80 % the figure is highlighted. It never stops or changes an agent.
- S7 Private: figures stay on the machine.

Out of scope: switching accounts, cost in money, history of use, limits by project.

## Tasks

- T0: find out, without implementing, which local source each agent has, whether it is documented and what it holds. Result: a table in this document, agent by agent, with evidence. An agent without an acceptable source is left out. Inline. Pending. Risk: none.
- T1 S1 S3 S6: domain: windows, age and warning. Depends on T0. Inline. Pending. Risk: none.
- T2 S2 S3 S5: the source of the first agent approved in T0. Inline. Pending. Risk: item 2 (close to credentials, and may touch foreign configuration).
- T3 S1 S4 S6: the figure in the interface and its setting. Inline. Pending. Risk: none.
- T4: other agents approved in T0, one task each. Pending.
- T5: README and both languages. Inline. Pending. Risk: none.

If T0 finds no acceptable source, this feature is dropped and the reason is recorded here.

## Acceptance

- With the source removed or malformed it says **No data**, not 0 %.
- A figure whose window has already reset is not shown as current.
- Turning it off leaves the agent's configuration byte for byte as it was, unless the user changed it meanwhile; then it is not overwritten and it says so.
- No test or run opens a connection to a provider.

## Sources to check in T0

| Agent | Candidate | Known so far |
| --- | --- | --- |
| Claude Code | The data it passes to its status line command | According to Orca's documentation it gives the five-hour and weekly percentages and their resets. Not checked here. It would occupy the user's status line: see S5. |
| Claude Code | `https://api.anthropic.com/api/oauth/usage` | Orca uses it by default with the token of the existing login. Rejected by S2. |
| Codex | Not known | Orca's documentation names no source. |
| OpenCode, Antigravity, Pi | Not known | Not researched. |

## Open points

- Where the figure goes. Recommended: the footer, only for the agent of the terminal on screen.

## Log

- L1: 2026-12-24, original requests, verbatim: "Compara este IDE con el IDE Orca y decime que  poodríamos agregar" and, after the comparison, "Redacta en odd todo lo que agregarías."
- L2: 2026-12-24, reference: [Orca, usage tracking](https://orca.dev/docs/agents/usage-tracking), read but not tried. It is the least certain of the six: its value depends on T0.
