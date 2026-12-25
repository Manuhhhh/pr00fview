# Compare attempts of several agents

Objective: give the same request to several agents, each in its worktree, and compare diffs, tests and proved contracts side by side. Status: plan only, nothing implemented or authorized. Order: 4 of 6; depends on `agent-worktrees.md` and on T2 of `diff-notes.md`. Proposed branch: `feature/compare-attempts` from `develop`.
Delivery: ask-on-risk. Runner: focused `./flint test --locked -p <crate> <filter>` while iterating, `make ci` before publishing.

## Specs

Requested: "Redacta en odd todo lo que agregarías." The proposal it refers to: "Comparar intentos. El mismo pedido a varios agentes, con los resultados lado a lado: diff, tests **y contratos probados**." Everything else below is a proposed assumption until the user accepts it.

- S1 Start: write a request, choose 2 to 4 agents (the same one may repeat) and a starting commit. Each attempt gets its worktree, branch and terminal, all from that same commit.
- S2 Request: the text is left in the prompt of each agent once it accepts pasted text. The user presses Enter in each one. An agent that never becomes ready is reported, with the text at hand to copy.
- S3 Table: one column per attempt: state of the agent, files and lines changed, tests, and contracts by verdict.
- S4 Tests and contracts run only when the user asks, one attempt at a time, under the rules of **Trusted folders**.
- S5 Freshness: each result belongs to the exact files of its attempt. If they change afterwards it is marked out of date. A result is never carried from one attempt to another.
- S6 Missing evidence: not run, failed to run, cancelled and unreadable are shown as such, never as passed or `Proved`. A column without results does not look better than one with failures.
- S7 Statements: the table marks a contract whose statement changed or disappeared against the starting commit. An attempt that proves more because it weakened a statement must not look like the best one.
- S8 No winner: Pr00fview neither ranks nor recommends. The user opens an attempt and carries on with it.
- S9 Diff: choose two attempts and compare a file between them, read-only.
- S10 Finish: keeping one touches nothing else. The rest are removed one by one with the safe removal of `agent-worktrees.md`.

Out of scope: mixing parts of several attempts, merging, an agent that judges the others, sending requests automatically.

## Tasks

- T1 S3 S5 S6 S7: domain of an attempt and its row, built from verdicts, freshness (`domain/freshness.rs`) and changed statements (`domain/statement.rs`). Inline. Pending. Risk: none.
- T2 S1 S2: create the group and leave the request in each prompt. Depends on `agent-worktrees.md` T2 and `diff-notes.md` T2. Inline. Pending. Risk: item 4 (waits for several programs to be ready).
- T3 S4 S5: run tests and verification against the folder of an attempt, not the open project. Inline. Pending. Risk: item 2 (runs the project's code).
- T4 S3 S6 S7 S8: the table. Depends on T1. Inline. Pending. Risk: none.
- T5 S9: compare a file between two attempts. Inline. Pending. Risk: none.
- T6 S10: README and both languages. Inline. Pending. Risk: none.

T1, T2 and T4, with diffs only, are the first usable version. T3 is what sets this apart and comes next.

## Acceptance

- Two attempts of the same commit show their own changes and neither sees the other's.
- After a verified attempt is edited, its verdicts say out of date.
- An attempt that removes a hypothesis or weakens a guarantee has that contract marked, though it is proved.
- An attempt whose verification was cancelled does not show a number of proved contracts as if it were complete.

## Design notes

- Verification uses the toolchain shared by the machine and a temporary folder that is not a sandbox: runs go one after another, never several at a time.
- Verdicts are kept for the open project today. T3 first has to find out what assumes a single root; if that is a wide change, it becomes a document of its own before touching it.
- Agents that share an account spend the same limits: see `usage-limits.md`.

## Open points

- Whether the group survives closing the app. Recommended: yes, as a list of folders; the results are computed again or read from the cache of verification when it applies.

## Log

- L1: 2026-12-24, original requests, verbatim: "Compara este IDE con el IDE Orca y decime que  poodríamos agregar" and, after the comparison, "Redacta en odd todo lo que agregarías."
- L2: 2026-12-24, reference: the [Orca repository](https://github.com/stablyai/orca), which describes one request given to five agents, each in its worktree, to compare the results and merge the best. Read but not tried. Nothing equivalent to contracts was seen there.
