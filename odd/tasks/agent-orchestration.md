# Pr00fview · Spawn, wait and report

Goal: an orchestrator agent in a Pr00fview terminal opens visible workers, each in its own worktree. Branch `feat/agent-orchestration` from `develop`. Delivery: `ask-on-risk`. Tests: `./flint test --locked -p <package> <filter>`; delivery to develop is high risk (runs programs), so `make ci`.

## Specs

- **S1.** `pr00fview --agents spawn <branch> "<task>"` creates branch and worktree (never over something that exists, without running hooks), opens a terminal in it in the list of the caller, without taking the window's focus, and starts the caller's agent (Claude Code or Codex, else Claude Code) with the task. Refused with the reason when no window holds the list.
- **S2.** The task is kept outside the repository; the typed line only points at it. The service builds the line: no command from the caller is ever run.
- **S3.** `pr00fview --agents report "<text>"` leaves a report for whoever spawned that worktree.
- **S4.** `pr00fview --agents wait` returns when there is a report, when a worker waits for the user, reports an error or is gone, or after about 100 s with the state of each worker.
- **S5.** Nothing is merged, pushed or removed. A report is another agent's claim, not proof evidence.

Approval is the permission prompt the orchestrator's agent shows for the command (assumption, told to the user, not objected).

## Tasks

- T1 (S1-S4) protocol and service. inline. done (service tests 19 passed; the first run caught a CLI question counting as a window)
- T2 (S1) window lists the spawned terminal. inline. done
- T3 (S1, S3, S4) CLI and docs. inline. done

## Log

- L1 (2026-12-25): "implementá spawn, wait y report después de la release. Quiero poder aprovecharlo lo antes posible para seguir desarrollando pr00fview".
- 2026-12-25: review of 0fe42eb approved with advisory findings. Fixed next: a command left armed after a failed or missing start, a second "finished" after a report, a worktree left behind by an unsafe task path, `tidings` untested (RED observed for the first two). Left as is: R1-002, the service does not check where the task file is (a same-user process already controls the terminals).
- 2026-12-25: review of 555862d blocked on R3-001/R4-001 (the report mark could swallow a later turn's end); fixed in 62c64b0, `make ci` passed, targeted validation approved. Pending, non-blocking: the retry hint of a failed spawn does not quote paths, and a refused spawn leaves its task file in the state folder. Not checked: a real run with a window and real agents.
- 2026-12-25 (user, verbatim): "hacé que el IDE le avise al orquestador cuando un worker reporta. tambien quiero que los subagentes de un orquestador esten claros con señalizacion visual" (screenshot: a tree drawn from the orchestrator's row to each worker). Delegated to workers on feat/notify-orchestrator and feat/worker-tree; earlier workers: fix/worker-exit-news, fix/spawn-retry-hint, docs/spawn-readme-order.
