# Agent profiles

Objective: choose in the footer which agents and models orchestrators and workers use. Branch: to be created from develop once the current work is committed. Tests: `./flint test --locked`; lint: `make lint`.

## Specs

- S1. "Quiero en el footer poder seleccionar perfiles de agentes, para abrir orchestadores con uno, para que los workers se puedan abrir con otro, incluso para elegir otros modelos."
- S2. "que se pueda switchear de perfil, asi yo tendria perfiles de distintos consumos, con codex, claude, mezclas, etc..."
- S3. "Un keybind para abrir un orquestador tmb."
- S4. "cuando uso algo que no es un perfil configurado, que los workers sean del mismo agente que los crea"

Assumptions (not asked by the user, to confirm): a profile holds, for the orchestrator and for workers, an agent and optionally a model and effort; it applies to integrated chats; with no profile selected nothing changes.

## Tasks

- T1 (S1, S2): profile model, persistence, footer selector. Done.
- T2 (S1, S4): workers open with the profile's worker agent and model. Done, after T1.
- T3 (S3): keybind that opens an orchestrator with the active profile. Done, after T1.

## Log

- L1 (2026-12-26): "Quiero en el footer poder seleccionar perfiles de agentes, para abrir orchestadores con uno, para que los workers se puedan abrir con otro, incluso para elegir otros modelos. y que se pueda switchear de perfil, asi yo tendria perfiles de distintos consumos, con codex, claude, mezclas, etc...
  Un keybind para abrir un orquestador tmb."
- L2 (2026-12-26): "Y que cuando uso algo que no es un perfil configurado, que los workers sean del mismo agente que los crea". Current behaviour: a terminal orchestrator gets a Claude Code or Codex worker, else Claude Code; an integrated one already gets its own agent.
- L3 (2026-12-27): "termina las tareas". T1-T3 finished on feat/agent-profiles; lint and ./flint test passed. The profile role type is `Setup` (develop already has `Role`). Not checked on screen.
