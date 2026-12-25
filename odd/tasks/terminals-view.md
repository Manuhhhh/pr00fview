# Pr00fview · Terminals view

Goal: see and quickly close the terminals of every project. Branch `feat/terminals-view` from `develop`. Delivery: `ask-on-risk`. Tests: `./flint test --locked -p <package> <filter>`.

## Specs

- **S1.** A "Terminals" button in the side bar rail opens a side bar panel on the left. "el selector debe desplegarse a la izquierda, en la ventana estan las terminales o chats". While it is open the bottom Workspaces block is hidden.
- **S2.** It lists the terminals of all projects at once, grouped project → worktree. The association is derived from the folder the terminal was opened in; nothing new is persisted. A folder outside Git is its own project. Each row shows the branch, the agent or "shell", its state and a close button that is always visible. Selecting a row opens that terminal.
- **S3.** The close button of a row behaves as the one in the side bar.
- **S4.** "Close finished (N)" closes at once the terminals where every tab has ended or is a shell with nothing running, and no tab has an agent. A project or worktree header closes all of its terminals.
- **S5.** A bulk close never ends a terminal with an agent working or waiting for a response, nor a pinned one.
- **S6.** Each worktree header shows its uncommitted added and removed lines, as `+12 −3`.

Assumption: a header's close needs a second press unless the user chose not to be asked. The "2h" age column of the sketch is left out: no start time is kept.

## Tasks

- T1 (S2, S4, S5) domain: placing, grouping and what counts as finished. inline. done, `feat(core)` commit (RED 4 failed, GREEN 4 passed)
- T2 (S1-S3) view, rail button and leaving it. inline. done, `feat(ui)` commit
- T3 (S4, S5) bulk close. inline. done, same commit
- T4 (S6) change counters. inline. done, `feat(ui)` commit (RED 1 failed, GREEN 1 passed)
- T5 (S1-S3) move the view to a side bar panel, replacing T2. inline. done, `feat(ui)` commit
- T6 visual polish of the panel. inline. done
- T7 rail button between Projects and Settings. inline. done

## Log

- L1 (2026-12-25): "Sí, implementalo así, con el botón de Terminales en la sidebar". Accepted sketch and earlier answers: "todos los proyectos a la vez. Para poder cerrar las terminales con rapidez. Creo que estaria bueno unn boton en la sidebar para tener ese recuadro con mas espacio".
- 2026-12-25: `terminal` 71 and `navigation` 54 tests passed, `make lint` clean. The window tests were written with the implementation: no RED was observed for T2/T3. Not tried by hand in a window.
- 2026-12-25: "agregá los contadores de cambios por worktree".
- 2026-12-25: "No me gusta que te agra una ventana entera, el selector debe desplegarse a la izquierda, en la ventana estan las terminales o chats".
- 2026-12-25: "El boton close es muy feo, diseña la UI pensando en transmitir una buena experiencia, UI estetica y que mantenga el profesionalismo y formalidad". Branch `feat/terminals-panel-polish`.
- 2026-12-25: "Agrega una separeacion entre worktrees por una linea blanca recta"; "el boton de terminals movelo entre settings y projects".
