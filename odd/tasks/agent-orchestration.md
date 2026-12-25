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
- 2026-12-25 (user, verbatim): "Quiero que el orquestador pueda cerrar automaticamente los subagentes de un proyecto. Para que no se acumulen terminales sin uso que consumen recursos" → worker on feat/close-workers (running).
- 2026-12-25 (user, verbatim): "push cuando esté todo integrado"; "reinstalá pr00fview cuando esté todo mergeado". Pending after integration.
- 2026-12-25 (user, verbatim): "Podriamos agregar una nueva seccion de AI en configuracion, para togglear todas estas features"; "tambien move los sonidos para ahi, para configurar sonidos de orquestadores y subagentes" → not started; one worker after feat/close-workers is merged: AI settings with toggles for spawn, close, report notification, worker instructions (editable there), and the sounds moved there with separate orchestrator and worker choices, all on and unchanged by default.
- 2026-12-25 (user, verbatim): "Estaria bueno que funcione asi asi proofview me puede mostrar eso que anotas con feedback visual"; then "dejala para la próxima tanda". Next batch, not this one: `pr00fview --agents task add/done`, and a per-project task list with states in the Terminals panel (pending, in progress, needs you, reported, done; the middle three derived from the worker).
- 2026-12-25 (user, verbatim): "Quiero tambien soporte del IDE para claude code codex mediante su SDK o como sea que se llame, tmb par pi antigravity, opencode. Asi se integra un poco mejor con las features de pr00fview que la terminal cruda" → next batch; research worker on docs/agent-integrations first.
- 2026-12-25 (user, verbatim): "Quierro que pr00fview pueda ser el programa por defecto a la hora de abrir archivos de codigo o texto." → next batch. Seen: only ci/appimage.sh writes a .desktop, with no MimeType nor %F; this machine's binary install has none; check that `pr00fview <file>` opens a single file (cli.rs).
- 2026-12-25 (user, verbatim): "QUiero quue si pr00fview ya esta abierto, que el archivo dentroo de la instancia de pr00fview que ya corre" → same next-batch feature as the default program: a file opened from outside goes to the running window (assumption: the window whose project holds it, else the last focused; a new window only when none runs).
- 2026-12-25 (user, verbatim): "Hace que se puedan organizar las tareas en tandas (por si hubiera mas de una)" → part of the next-batch task list: tasks belong to a batch, shown grouped, the current one first.
- 2026-12-25 (user, verbatim): "Agrega las features pendientes de odd antes de que anotaras essto" → listed as their own backlog batch, older than today's requests; listing does not authorize them. Unstarted plans: agent-notifications.md (T1-T7), claude-ide.md (T1-T6, overlaps the agent integrations), compare-attempts.md (T1-T6), usage-limits.md (T0-T5), voice-dictation.md (T0-T8). Also: workflow-extensions T5, noted in editor-extensions.md as pending verification and review (not re-checked).
- 2026-12-25 (user, verbatim): "Agrega una manera de chequear el estado de un agente, para verificar que no este colgado con un shell o algo asi" → this batch, worker on feat/agent-status. Seen the same day: a worker's test run hung for 24 minutes and nothing showed it.
- 2026-12-25 (user, verbatim): "tambien quiero que el orquestador cuente todos los subagentes trabajando en worktrees" (screenshot of the terminals list: one orchestrator row and eleven workers, most Done, no count) → this batch, worker on feat/worker-count. Assumption: a count on the orchestrator's row.
- 2026-12-25 (user, verbatim): "Quiero que el IDE automaticamente pueda nmonitorear los recursos y con aprendizaje poder postergar comandos o tareas para qaue no coman el 100% de los recursos o la ram. Esto en el modo integrado con pr00fview, no en el de terminal" → next batch, after the integrated agent mode (docs/agent-integrations.md), which it needs.
- 2026-12-25 (user, verbatim): "Hace que los agentes puedan definir un lint check build test y lo puedan asociar a comandos de pr00fview, asi es mas facil para el IDE intuir el coste y sacar metricas." → next batch, before the resource governor, which feeds on these measurements. Trust: what an agent declares runs a program; it needs the user's approval and must not be taken from the repository unasked.
- 2026-12-25 (user): "sí, cerrá los 7 terminados" → approved closing the seven finished and reported workers by hand.
- 2026-12-25 (user, verbatim): "El propio ide se encargaria de ordenar y manejar esas solicitudes" → the IDE owns the queue of declared commands: it orders and runs them; agents only ask.
- 2026-12-25 (user, verbatim): "de paso se podria dar feedback visual de una build en curso o prueba" → next batch, with the command queue: show what is running and what is waiting.
- 2026-12-25 (user, verbatim): "Tambien quiero una pantalla inicial de \"Lets personalize your experience\" donde podes confugrar temas, fondos algun preset o cuestion visual, quizas alguna organizacion o distribucion de la UI del IDE para que uno pueda elegir dependiendo el IDE que venga, asi le es mas familiar, nivel de integracion con ia y codigo, una \"recommended experience\" que tiene code y ai. y otras dos por meme (que probablemente sean usadas) No ai. para los haters o alguna frase en chiste y only ai con alguna otra gastada como \"If you don't believe in yourself, you can just tell him, claude make it better, no mistakes.\"" → next batch, after the AI settings it builds on.
