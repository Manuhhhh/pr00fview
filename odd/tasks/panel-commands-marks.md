# Unified Tasks/Commands panel, command categories and atomic image marks

Base: `develop` at d0649e7. Delivery: ask-on-risk, local only (no push). Runner: `./flint test --locked -p <package>`.

## Specs

User's words are quoted verbatim; anything marked "Assumption" is not a user request.

- S1. "Unifica tasks y commands en un solo panel, las tareas deben estar arriba y los comandos flotantes abajo." Assumption: the side switch becomes `Diff | Tasks`; the Tasks view lists tasks and holds the commands in a floating card at the bottom. The commands state mark moves to the Tasks segment.
- S2. "Tambien quiero mejor integracion con los commands que crea el agente, para que los pueda categorizar como run build test y se adhieran a las opciones del proyecto" (the toolbar buttons Lint, Check, Tests, Build, Run). Assumption: a command has a category independent from its label (`command set ... --kind <kind>`), several commands may share one, and each is listed in that button's menu. A label that equals a category still works without `--kind`. Agent instructions mention it.
- S3. "También implementa una forma de crearlos manualmente". Assumption: a form in the commands card (name, line, category); a command the user writes needs no further approval.
- S4. "y de ocultar los que vienen con la extension." Assumption: hide and show again each extension-provided command from the button menus, remembered per project.
- S5. "Mejora en el chat de agente integrado los [Image#num]. para que se comporten como un caracter, si muevo el cursor, se pueda poner al final o al principio, no borrar el texto de en medio solo el bloque enterro". An `[Image#n]` mark is one character: cursor moves jump over it, a click or vertical move lands on its start or end, Backspace/Delete (also by word) remove the whole mark, a selection never cuts it. Assumption: only in the chat composer; a mark removed this way drops its attachment as before.
- S6. "Quiero que en las terminales se coloreen los URL o rutas de archivos". URLs and file paths in terminal output are drawn in a link color without needing to hover. Assumption: existing link opening stays as it is.
- S7. "y que las terminales reciban el hover del mouse, porque hay funciones que necesitan de él para reflejarse en un tui". A TUI that asks for mouse motion receives pointer movement with no button pressed. Assumption: programs that do not ask for it receive nothing new.
- S8. "Quiero que las preferencias de permissions model effort y paralel planning se guarden". The integrated chat remembers the chosen permission level, model, effort and parallel planning across new chats and restarts. Assumption: model and effort are remembered per agent; a resumed chat keeps its own where the agent already restores them.
- S9. "Quiero que estos reportes de pr00fview tengan un estilo distinto a los mensajes del usuario como de notificacion o algo expandible, pero que se note que es un mensaje del sistema". In the integrated chat, `[Pr00fview]` messages are shown as a collapsed, expandable system notice, not as a user bubble. Assumption: the same applies to the `[Pr00fview]` text appended to a user message (parallel planning); the text sent to the agent does not change.
- S10. "Cuando despliego el effort quiero que el slide este en el punto del esfuerzo seleccionado y que siempre diga el nivel de esfuerzo el boton. Nuna Effort". The opened effort slider has its knob on the selected level, and the button always names the level, never "Effort".
- S11. "Quiero que los workers se abran como ventanas integradas si los levanto una ventana integrada". A worker spawned by an integrated chat opens as an integrated chat; one spawned from a terminal stays a terminal.
- S12. "quiero que antes de enviar un mensaje a un worker (al presionar enter), salte un cartel de confirmacion, preeguntando si estoy seguro de que quiero escribirle al worker individualmente y que se lo puedo informar al orquestador para que se encargue de informarle manteniendo la coordinacion". Assumption: the dialog offers send to the worker, tell the orchestrator (which relays it) and cancel.
- S13. "Mejora visualmente las opciones" (the question card with options in the integrated chat, screenshot in L10, where descriptions are also cut off). Each option is clearly a selectable row, its description wraps in full, and the selected one stands out; keyboard and click behaviour unchanged.
- S14. "Quiero que si un comando esta corriendo y se añade un mensaje a la queue, que el comando quede in background y el agente reciba el mensaje". In the integrated chat, queuing a message while a command runs moves that command to the background (not stopped) and delivers the message. Assumption: Claude Code, whose background request already exists; other agents keep queuing.
- S15. "Quizas conviene cambiar la forma en la que se da ese contexto, planteando que procesos largos y pesados deben ser commands para que pasen por la cola y se regule el consumo de recursos" plus, accepted: `command run --wait` waits its turn and returns result, exit code and the last log lines. Instructions say builds, tests, lint, installs, benchmarks and anything heavy or over about 30 s go through the queue (quick things stay in bash). Approval is not relaxed.
- S16. Accepted proposal: "Instructions for orchestrators" in Settings → AI, like "Instructions for workers", given to agents that orchestrate.
- S17. Accepted proposal: a README section of its own for the agentic features (parallel planning, command queue as resource control, worker and orchestrator instructions, creating extensions), reachable from the intro and "Where to go".
- S18. "Tambien quiero una terminal de debugging y un boton para debugs integrado en el ide, (que funcione igual que los otros)". A Debug button beside the others, with the same behaviour (ways offered by extensions, hide/show, declared commands of category `debug`, manual creation, state marks), that runs the debugger in its own debug terminal where the user can type. Assumption: it launches command-line debuggers; no breakpoint gutter or debug adapter UI.
- S19. "Quiero que se puedan fijjar comandos de run o tests para que salgan arriba del todo". Any command in a button menu (extension or declared) can be pinned and unpinned; pinned ones are listed first, remembered per project. Assumption: available in every button menu, not only Run and Tests.
- S20. "quiero que cuando hago click en compact, me diga \"Are you sure?\" en amarillo y si clickeas de nuevo se compacta". In the integrated chat the first click on Compact shows "Are you sure?" in yellow; a second click compacts. "que el are you sure dure dos segundos": after two seconds without a second click the button is restored. Assumption: a click elsewhere restores it too.
- S21. "quiero que parallel planning tenga un icono de info al lado y si le haces hover, que salga un texto flotante que explica muy brevemente que esa funcion inyecta instrucciones al orquestador para que pueda paralelizar tareas aprovechando las funciones de pr00fview". An info icon beside Parallel planning with that short hover text (UI copy in the app languages).
- S22. "Quiero que las tareas, cuando clickeas una, se desplieguen los commands y al mismo tiempo se focusee la ventana de esa tarea, que solo se pueda desplegar uno a la vez, y que cuando te moves de ventana, se pierda el focus, que si vuelvo a una ventana de una tarea, se despliegue y resalte para saber que es de esa tarea". Clicking a task unfolds its commands and focuses its worker's window; only one task is unfolded at a time; moving to a window of no task folds and unhighlights it; returning to a task's window unfolds and highlights that task.

## Tasks

- T1. Atomic image marks in the composer (S5) — delegated, done: 17e34d0 on feat/atomic-marks; done: 17e34d0, merged into develop.
- T2. Unified panel, command categories, manual creation, hiding extension commands (S1-S4) — delegated (parallel writer); done: a3d1299 7c5b334 c029ff4, merged into develop.
- T3. Color URLs and file paths in terminals (S6) — delegated (parallel writer); done: 3d24c5c, merged into develop.
- T4. Report mouse hover to TUIs (S7) — delegated (same writer as T3, shared files); done: 6eeb19c, merged into develop.
- T5. Persist chat preferences (S8) — delegated (parallel writer); done: 81811d1, merged into develop.
- T6. Show Pr00fview notices as expandable system messages (S9) — delegated (same writer as T5, shared agent_view.rs); done: 08d9d39, merged into develop.
- T7. Effort slider knob and button label (S10) — delegated (same writer as T5); done: c72cba7, merged into develop.
- T8. Integrated workers and confirmation before writing to a worker (S11-S12) — delegated, blocked on T2-T7 reaching develop (shared service, chat and terminal files).
- T9. Better question card options (S13) — delegated (parallel writer); done: bcb4850, merged into develop.
- T10. Background the running command when a message is queued (S14) — delegated (same writer as T8), pending.
- T11. Queue rule in agent instructions and `command run --wait` (S15) — delegated (parallel writer), pending.
- T12. Orchestrator instructions (S16) — delegated (parallel writer), pending.
- T13. README section for agentic features (S17) — blocked on T8, T10, T11, T12 merged.
- T14. Debug button and debug terminal (S18) — delegated (parallel writer), pending.
- T15. Pin commands in the button menus (S19) — delegated (same writer as T14), pending.
- T16. Confirm before compacting (S20) — delegated (same writer as T8, agent_view.rs), pending.
- T17. Info icon on Parallel planning (S21) — delegated (same writer as T8), pending.
- T18. Task click unfolds and focuses, following the window on screen (S22) — delegated (parallel writer), pending.

## Log

- L1 (2026-12-26). "[Image#1] Unifica tasks y commands en un solo panel, las tareas deben estar arriba y los comandos flotantes abajo.
Tambien quiero mejor integracion con los commands que crea el agente, para que los pueda categorizar como run build test y se adhieran a las opciones del proyecto: [Image#2]. También implementa una forma de crearlos manualmente y de ocultar los que vienen con la extension.

Mejora en el chat de agente integrado los [Image#num]. para que se comporten como un caracter, si muevo el cursor, se pueda poner al final o al principio, no borrar el texto de en medio solo el bloque enterro"
- L2. Screenshots: `/home/mnh/.cache/pr00fview/attachments/pasted-1798327771482863418-0.png` (Diff/Tasks/Commands switch), `pasted-1798327842347990696-0.png` (toolbar buttons).
- L3. Route: two parallel writers, disjoint surfaces. T1 owns `core/src/domain/buffer.rs`, `core/src/domain/prompt.rs`, `app/src/ui/editor.rs`, `app/src/ui/terminals/agent_view.rs`. T2 owns the rest it needs, never those four.
- L4 (2026-12-26). "Quiero que en las terminales se coloreen los URL o rutas de archivos". T3 owns `app/src/ui/terminals/links.rs`, `screen.rs` and the terminal link domain code; never the T1 files; T2 is told apart by not owning these.
- L5 (2026-12-26). "y que las terminales reciban el hover del mouse, porque hay funciones que necesitan de él para reflejarse en un tui". Goes to the T3 writer: both touch `screen.rs`.
- L6 (2026-12-26). "Quiero que las preferencias de permissions model effort y paralel planning se guarden". T5 runs in its own worktree.
- L7 (2026-12-26). "[Image#1] Quiero que estos reportes de pr00fview tengan un estilo distinto a los mensajes del usuario como de notificacion o algo expandible, pero que se note que es un mensaje del sistema". Screenshot: `/home/mnh/.cache/pr00fview/attachments/pasted-1798328854344357872-0.png`.
- L8 (2026-12-26). "[Image#1] Cuando despliego el effort quiero que el slide este en el punto del esfuerzo seleccionado y que siempre diga el nivel de esfuerzo el boton. Nuna Effort". Screenshot: `/home/mnh/.cache/pr00fview/attachments/pasted-1798329043798692638-0.png` (knob on low while medium is ticked).
- L9 (2026-12-26). "[Image#1] Quiero que los workers se abran como ventanas integradas si los levanto una ventana integrada, y quiero que antes de enviar un mensaje a un worker (al presionar enter), salte un cartel de confirmacion, preeguntando si estoy seguro de que quiero escribirle al worker individualmente y que se lo puedo informar al orquestador para que se encargue de informarle manteniendo la coordinacion". Screenshot: `/home/mnh/.cache/pr00fview/attachments/pasted-1798329248232772390-0.png` (worker tabs).
- L10 (2026-12-26). "[Image#1] Mejora visualmente las opciones". Screenshot: `/home/mnh/.cache/pr00fview/attachments/pasted-1798329768663789368-0.png`.
- L11. Commands branch review (lineage review-91146dd9f696c870): R3-001 fixed in c029ff4, R3-002 false positive; targeted validator could not inspect the trees (reported on gentle-ai#5334, user chose report and continue); decline refused as stale, authority left as is.
- L12. All writers done, nothing merged: T2 a3d1299 7c5b334 c029ff4; T3/T4 3d24c5c 6eeb19c (Risk item 6, verifier at feature end); T5-T7 81811d1 08d9d39 c72cba7 (native review approved); T9 bcb4850. Trial merge of the five branches into develop: no conflicts. No visual check of any change.
- L13 (2026-12-26). "Dale": user authorized merging into develop. Five branches merged (3f16741); full suite 1779 passed, make lint clean; branches and worktrees removed.
- L14 (2026-12-26). "Veo que usas bash de flint test en vez de crear nuevos commands, eso es por falta de contexto o integracio o alguno de eso?
Quiero que si un comando esta corriendo y se añade un mensaje a la queue, que el comando quede in background y el agente reciba el mensaje"
- L15 (2026-12-26). "Ah, implementalo" (to the proposal: new instruction rule plus `command run --wait`, without relaxing approval).
- L16 (2026-12-26). "En el readme se describen las features agenticas? La planificacion paralela, la cola de commands para regular recursos, la inyeccion de instrucciones a workers (falta inyeccion a orquestadores). la creacion de extensiones?" then "Sí" to launching both proposals.
- L17 (2026-12-26). "Tambien quiero una terminal de debugging y un boton para debugs integrado en el ide, (que funcione igual que los otros)"
- L18 (2026-12-26). "Quiero que se puedan fijjar comandos de run o tests para que salgan arriba del todo"
- L19 (2026-12-26). "quiero que cuando hago click en compact, me diga \"Are you sure?\" en amarillo y si clickeas de nuevo se compacta"
- L20 (2026-12-26). "que el are you sure dure dos segundos"
- L21 (2026-12-26). "quiero que parallel planning tenga un icono de info al lado y si le haces hover, que salga un texto flotante que explica muy brevemente que esa funcion inyecta instrucciones al orquestador para que pueda paralelizar tareas aprovechando las funciones de pr00fview"
- L22 (2026-12-26). "[Image#1] Quiero que las tareas, cuando clickeas una, se desplieguen los commands y al mismo tiempo se focusee la ventana de esa tarea, que solo se pueda desplegar uno a la vez, y que cuando te moves de ventana, se pierda el focus, que si vuelvo a una ventana de una tarea, se despliegue y resalte para saber que es de esa tarea". Screenshot: `/home/mnh/.cache/pr00fview/attachments/pasted-1798332523344736388-0.png`.
- L23 (2026-12-26). "Mergea, revisa y publica una release", then "reinstala antes de publicar la release / de hecho dejame chequear las cosas antes": release is on hold until the user says so. Merged at 1b710d5, suite and lint green, installed to ~/.local/bin.
- L24. Independent verifier over d0649e7..1b710d5: F1 High (choosing Ask is dropped while disconnected, stored accept-edits stays on; commands.rs choose_level, client.rs request, service.rs restore_edits). F2 High (Send to the worker replays Enter without rechecking, can answer a permission prompt; service.rs Command::Enter). F3 Medium-high (older window swallows Enter: confirm sent without capability check). F4 Medium (relayed text and clear_draft trust a guessed prompt copy; mouse cursor moves not tracked). F5 Low (worker permission limit lost on service restart). F6 Low (older window cannot approve a command whose category differs from its label).
