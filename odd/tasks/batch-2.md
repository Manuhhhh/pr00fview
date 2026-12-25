# Batch 2 (after agent orchestration)

Target `develop`, one branch per task, at most 3 workers at once (memory). Runner: `make ci`. Keep README and docs current with every change.

## Specs

Verbatim requests and assumptions are in `odd/tasks/agent-orchestration.md`, section Log.

- **S1.** "limita el alto maximo de la ventana de workspaces segun el zoom": the Workspaces panel has a maximum height that follows the zoom and never squeezes the sections above into each other.
- **S2.** "Quiedro ver un rectangulo transparente que señale el tamaño del contenedor que contiene al scroll": a translucent scrollbar track as tall as the scrolled container (assumption).
- **S3.** `pr00fview --agents task add/done`; per-project list in the Terminals panel (pending, in progress, needs you, reported, done; the middle three derived from the worker), grouped in batches ("tandas"), the current one first.
- **S4.** First-run screen "Let's personalize your experience": theme, background, presets, UI layout by the IDE one comes from, AI level. Code + AI, recommended: "You write. Agents write too. Checks decide." No AI (really turns every AI feature off). Only AI: "If you don't believe in yourself, just tell it: 'Claude, make it better. No mistakes.'" All changeable later in Settings.
- **S5.** Pr00fview can be the default program for code and text files; a file opened from outside goes to the running instance.
- **S6.** Command queue owned by the IDE: agents declare commands (build, run, lint, check, test, and custom ones listed as "Commands"); the user approves each before it runs, and again when it changes; nothing is taken from the repository unasked. Shows running, queued, passed, failed. Limit for a hung command: longest successful run + 20% (configurable), warning only; no limit before a successful run.
- **S7.** Footer buttons run the declared command of their label; the agent says whether it overrides the extension's, which stays in the button's list.
- **S8.** Integrated agent mode (docs/agent-integrations.md), then a resource monitor that postpones commands, in that mode only.

## Tasks

Wave A (independent):
- T1 (S1) worker. pending
- T2 (S2) worker. pending
- T3 (S3) worker. pending

Wave B:
- T4 (S4) pending
- T5 (S5) pending
- T6 (S6, S7) pending

Wave C:
- T7 (S8) pending; needs the user's decision on the protocol dependency first

## Log

- L1 (2026-12-25, user, verbatim): "vamos con la siguiente tanda".
- 2026-12-25: not started yet: the running terminal service is from another version, so the new CLI cannot spawn until every terminal and window is closed.
