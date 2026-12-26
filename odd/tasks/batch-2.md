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
- **S9.** Follow-ups of the review of batch 1: `close` acts on a worker with no reported state and selects by folder; `Dismiss` is lost with no window; a report line can stall after some Enter or wheel input; a flaky 200 ms wait test.
- **S10.** "quiero que los subagentes de un orquetstador se puedan contraer para no mostrar todos": an orchestrator's workers can be collapsed in the terminal lists. "Y uno de estos por sesion, no por agente" (screenshot of the collapsed rail showing P, F, F): the rail has one icon per session, the orchestrator's with its workers in it (assumption), which still signals a worker that needs you or failed.
- **S11.** Advisories of the wave A review: an unreadable task list renews the notice every 2 s and drops the last list read; a failed worktree listing looks like a folder outside Git; no process test covers `report` marking a task. From the T8 review: pending dismissals live only in the service's memory and README promises more than that; a test in session_tests.rs writes its expectation after the switch it checks.
- **S12.** "quizas mas que workspaces se podrian llamar work branches o algo asi", then "Vamos con sessions": the terminal workspaces of the side bar are called **Sessions** in the interface and the docs. Opened folders keep their name.
- **S13.** (amends S6) "Cuando el ide tenga el umbral de tiempo, que el orquestador pueda decidir si cortar el proceso o no (quizas tardo mas porque se borro target y hubo que reconstruir la cache), que el orquestador juzgue eso": passing the limit never stops a command by itself. The orchestrator is told, with what it needs to judge (command, elapsed, usual longest, processor time), and can stop it or leave it running; the user can always stop it. Assumption: a command with no orchestrator only warns.
- **S14.** "Saca este simbolo el principal" (screenshot: the "1" and turning mark at the lower right of the orchestrator's row, above its workers): the orchestrator's row, the one with workers, does not show that count and mark (assumption); the workers' rows keep it.
- **S15.** "Aun no implementaste que los reportes lleguen al orquestador?": a report reaches the orchestrator in real use. Seen: no notice line arrived in a whole session. Likely from the code: Enter pressed during a turn holds it until another turn starts; keys and wheel mark unsent text. A turn that ends releases such an Enter, and a report still held is visible on the orchestrator's row with a way to deliver it.
- **S16.** "corregi el error de que no te llegan los reportes, quiero que cuando terminan de trabajar siempre envien un reporte": every worker that finishes leaves a report that reaches its orchestrator; one that ends without running `report` still produces a notice saying so.
- **S17.** "Quiero que ahora una session tenga todas las ventanas de terminales unificadas, o sea, que las puedas ver arriba y te permita ver el worktree y el diff con un simple alt + num". Assumption: the top bar of a session holds its own terminals and those of its workers; Alt+number (today's terminal pick) shows one, and the explorer, the Git panel and the diff follow its worktree.
- **S18.** "quiero que se pueda configurar un agente por defecto al crear una sesion para que se abra primero, puede ser de terminal como claude codex, pi, etc.. o integrado del IDE cuando tengan soporte": a setting picks the default agent; a new session opens it first. Terminal agents now; IDE-integrated ones once T7 supports them.
- **S19.** "Quiero que el orquestador pueda eliminar los worktrees que ya no tienen uso": an `--agents` command lets the orchestrator remove unused worktrees. Assumption: unused means merged, clean and with no open terminal; anything else is refused with the reason, nothing is forced, and branches are kept.
- **S20.** "elimina esto. Se deben enviar solos" (screenshot: "2 reports held" with a Deliver button on the orchestrator row, state Done): reports are submitted by themselves; the held line and the button are removed. Constraint kept: never press Enter over text the user typed and did not send.

Decisions (2026-12-25, user):
- S6: the hung warning has a 30 s floor, configurable.
- S4: "Only AI" is a real preset: every AI feature on and the agents' terminal in front, the code one click away; it never approves commands by itself.
- S8: ACP with the official `agent-client-protocol` crate, OpenCode first; check that `preserve_order` in `serde_json` changes no stored file, digest or test. One short real OpenCode session in a disposable repository is authorized.
- Delivery: push `develop` and reinstall pr00fview at the end of each wave.
- Older unstarted plans stay out of this batch.
- **S21.** "Quiero que el diff de las otras terminales de la sesion quede precargado en ram asi no toma tiempo volver a calcularlo": the diffs of the worktrees of a session's other terminals are kept preloaded in memory, so switching shows them without computing again. Assumption: what is shown from memory is refreshed in the background when the worktree changes, and memory is bounded. Amended: "Podes mostrar uno viejo y que mientras se recalcule el nuevo, pero que siempre se vea algo": a diff kept from before is shown at once while the new one is computed; the view is never left empty or loading.
- **S22.** "me figuraba esto en el chat" (screenshot: an orchestrator message left unsent in a worker's prompt), then "Si" to: messages from an orchestrator to its own workers are submitted by themselves, under the same rule as reports (turn over, empty prompt, quiet time); between other agents `send` stays as it is.
- **S23.** "Quiero que las tareas y las tandas se puedan visualizar en lo que hoy es unicamente el git diff, quiero que tengas arriba un switch (botones clickeables) para ver el diff o las tareas": the panel that shows only the Git diff beside the terminal gets a switch of clickable buttons at its top, Diff or Tasks; Tasks shows the tasks and their batches.
- **S24.** "agrega un parametro para lanzar el ide con la pantalla de lets personalize your experience".
- **S25.** "Esto sigue siendo proofview, el aviso no tiene sentido" (screenshot: "Changes from feat-integrated-agent — the open project is proofview" over the diff of a worktree of the same project).
- **S26.** "quiero que en el footer abajo a la izquierda figure si corre algun LSP".
- **S27.** "Si hay mas de un LSP instalado para el archivo, que se pueda seleccionar". Assumption: from the footer entry, choose one server or all (today's behavior, the default); remembered per file suffix.
- **S28.** "este boton tambien deberia ser sessions, ya que cumple la misma funcion que el otro, de hecho me gustaria que se pueda configurar si existe uno otro o ambos" (screenshot: the footer >_ button), "Y que por defecto venga solo el que hoy es terminal", "Es el de la barra laterlal": Then "Me refiero a que el de la barra lateral es lo mismo que el panel de sessions" and "Esos alternar, la terminal del footer no la toques". So: the two alternate, the side bar Terminals panel (renamed Sessions) and the Sessions list; a setting shows one, the other or both; the side bar one by default. They are not merged. The footer >_ terminal button does not change.
- **S29.** "Quiero que esto sea mas detallado, tenga una rueda animada, sea mucho mas estetico, use colores y muestre la cantidad de comandos que estan ejecutan en lo posible, que se pueda extender y ver los comandos especificamente." (screenshot: the task list of the Tasks view). Assumption: the commands of a task are the processes below the agents working on its branch, as `--agents status` lists them.
- **S30.** "Quiero que solo IA pase a ser solo sessions y terminales. Fuera editor", after "yo pensaba en convertir el IDE en un claude o chatgpt, dejar solo la funcion de sessions y terminales. y sacar el resto, solo abrir archivos que te cite o ponga rutas el agente". So: the Only AI level shows only sessions and terminals (with the Diff/Tasks panel); the editor, file tree and the rest are hidden, not deleted, and the other levels do not change. Assumption: a path the agent writes still opens with Ctrl+click, to read it, and closing it returns to the terminals. Then "el modo only ai deberia verse como claude o chatgpt, evidentemente solo cubriendo lo que trae el IDE y desactivando el resto. pero que la interfaz pase a ser eso, sin explorer" (screenshot of the Claude desktop app). So: a side bar with New, Search, projects and the list of sessions; the main area, with no session chosen, is a greeting and a box to describe a task (project, agent) that starts a session; only what the IDE already offers, no explorer and no editor. Original look and artwork: that screenshot is a layout reference, not to be copied (no mascot, logo or name). Assumption: sending the box opens a session with the default agent and gives it the text as its first prompt.
- **S31.** "Tmb que sea clara visualmente la separacion de batches".
- **S32.** "Hace que los workers tengan que usar los proofview run para las tareas que existan, como run check test, build. Si esta definido, deben usarlo. Solo si no es util para el caso y se va a reutilizar en el futuro, crear un nuevo run. y usar pr00fivew. Y si es una excepcion y csao unico, ejecutarlo fuera del run". Decision (user, "por repo"): one approval of a command covers every worktree of the same repository; a changed line or `--overrides` still asks again.
- **S33.** "Y que haya feedback visual de cuando se hace el build, run, check, test, etc..."
- **S34.** "agrega un panel mas de procesos o comandos o como lo quieras llamar" (screenshot: the Diff and Tasks buttons). So: a third view in that switch.
- **S35.** "y estos iconos de scripts pasen a verse a la derecha de donde salen las ventanas de archivos, que se haga un espacio para poner los mas genericos, run check lint tests  build y se vea el icono cuadrado sin nombre, solo si le haces hover que se pueda ver el nombre. Para los que no sean tan comunes que sigan saliendo en el footer" (screenshot: the footer buttons). Assumption: Run, Check, Tests, Lint and Build move to the right end of the bar of open files as square icons with the name on hover; their menus and behavior stay; everything else, the terminal button included, stays in the footer.
- **S36.** "Agrega un modo yolo que aprueba todo". Assumption: "todo" is every declared command. Off by default, turned on only in the window (no `--agents` command or agent can do it), and visibly marked while on. It does not change other trust questions (language servers, repository hooks, extensions).
- **S37.** "Tiene que mejorar demasiado visualmente el panel de lets personalize your experience, quiero que sea fachero y  estetico, podes agregar animaciones, que este todo oscuro y te salgan las primeras opciones, quiero que se vean como bocetos o ilustraciones simplificadas de como se veria cada opcion, la idea es que al elegir puedas ver en vivo lo que elegir y pasar a los siguiente". So: one choice per step, on a dark screen; each option is a simplified drawing of how it would look; choosing shows the result live; then the next step. Then "Tiene que transmitir una sensacion de un espacio propio a medida y bien cuidado". And "Agrega mas temas de colores tambien": more color themes to choose from, there and in Settings.
- **S38.** "quiero que salga un circulo en diff tasks o commmands cuando algo cambia en alguno de esos paneles." Assumption: a dot on the button of a view that is not on screen, when what it shows changes; opening the view removes it.
- **S39.** "Y que arriba se note claramente quien es el orquestador , en el titulo de la ventana y con coloresy quienes los workers" (screenshot: the tab bar of a session). So: the tabs of the bar and the window title tell the orchestrator from its workers, with color and not only color.
- **S40.** "El objetivo es paralelizar, que el ide le deje claro al agente que mientras se revisa un report se puedan crear nuevos worktrees con implementaciones en progreso". So: what Pr00fview tells an orchestrator (the report notice, spawn and wait output, agent instructions) says to keep spawning pending work while a report is reviewed.
- **S41.** "que en sessions de la barra lateral no se vean las tareas."
- **S42.** "tambien quiero que figuren arriba del todo las sesiones del proyecto seleccionado actualmente". So: in the side Sessions panel the group of the open project is first.
- **S43.** "quuiero poder hacer click en una tarea en progreso y que se me muestre la terminal del worker que trabaja en esa tarea".
- **S44.** "Tenes manera de ver que batches existen para elegir en donde colocar una tarea sin contexto de antes?" So: `--agents task list` with batches, tasks and states; agents are told to read it before adding; `spawn` can name the task so it is linked without a manual `--branch`.
- **S45.** "Quier que al hacer click en el + de abrir una terminal se desplieguen las opciones con los habilitados en configuracion pueden ser todos los programas de claude codex opencode, etc.. o las integraciones. Estos igual deben habilitarse en la configuracion y tambien en el lets personalize your experience".
- **S46.** "y que el IDE recuerde cuantas terminales hay abiertas y cuantas con trabajo activo cada que lanza una tarea o recibe un reporte". Assumption: "recuerde" means remind the orchestrator, in the spawn output and the report notice.
- **S47.** "tambien quiero que en estas ventanas se reduzca la cantidad de informaicon para que se pueda leer el titulo. Quiero un icono de un le agente que se usa a a la izq y terminal para las terminales, (icono de opencode, claude codex, antigravity, pi). el estado debe reflejarse en el color del icono, working = amarillo, done = verde. y listo, el resto del espacio debe ser para el titulo de la ventana, el pin y la cruz para cerrar".
- **S48.** "me gusta mucho, pero quiero que esten agrupados arriba los oscuroos y abajo los claros y mostra 5 y 5 de cada. sumado a eso. Antes de siquiera arrancar, que salga una pantalla negra, un welcome animado con degradados o algo asi y un texto de lets personalize your experience, despues se achica y se mueve arriba y aparece la ui de la personalizacion". Assumption: two rows, five dark on top (Pr00fview, Ocean, Blood, Ember, Moss) and five light below, adding three light themes; the other dark themes stay in Settings.
- **S49.** "run a la derecha del todo, build a su izquierda, tests a la izquierda, check a la izquierda, lint a la izquierda, esas prioridades".
- **S50.** "Hace que cuando creas worktrees o eliminas te recuerde los worktrees que existen para que los borres." So the output of `--agents spawn` and `worktree remove` lists the existing worktrees and which can be removed.
- **S51.** "que se use una funcion propia de pr00fview para remover los worktrees con mas seguridad, solo para asegurar que un rm -rf mal redactado no borre nada importante".
- **S52.** "reemplaza los iconos", after "esos logos no estan bien, reemplazalos por SVG fieles a los originales". So the agent icons of S47 are the vendors' own marks, tinted by state.
- **S53.** "y saca los iconos de estrella y enter con los textos orch y worker, ocupan espacio del titulo". The colored mark of the role stays (S39).
- **S54.** "hace que una tanda hecha al 100% se oculte". The Tasks panel hides completed batches. The command keeps the history.

## Tasks

Wave A (independent):
- T1 (S1) worker. done, 1ba2ad0
- T2 (S2) worker. done, be8b533
- T3 (S3) worker. done, 3bc215e
- T8 (S9) worker. done, reviewed
- T9 (S10) worker. done, 23a90ae; rail icon per session moved to T11

- T10 (S11) done, in develop
- T11 (S10 rail, S12, S14) inline. done, 00c4e90
- T12 (S15, S16) done, in develop (5dd904f); live check after the service restart
- T13 (S17) worker. done, released in 0.12.0
- T14 (S18) done, in develop; the integrated choice after T7
- T15 (S19) worker. done, released in 0.12.0
- T16 (S20) done, released in 0.12.0
- T17 (S21) done, in develop
- T18 (S22) done, in develop
- T19 (S23) done, in develop
- T20 (S24) inline. done, in develop
- T21 (S25) inline. done, in develop
- T22 (S26) inline. done, in develop
- T23 (S27) done, in develop
- T24 (S28) done, in develop
- T25 (S29, S31, S33, S34) done, in develop
- T26 (S30) done, in develop
- T27 (S32, S36, S40) done, in develop
- T28 (S35) and T32 (S39) done, in develop
- T29 (S37) done, in develop
- T30 (S29, S33) done, in develop
- T33 done, in develop
- T35 (S41, S42) inline. done, in develop
- T36 (S43) and T31 (S38) done, in develop
- T37 (S44), T39 (S46) and S50 done, in develop
- T38 (S45) done, in develop
- T40 (S47) done, in develop
- T41 (S48) done, in develop
- T42 (S49) done inline
- T43 (S51) done, in develop
- T44 (S52) done, in develop
- T45 (S53) inline. done, in develop
- T46 (S54) inline. done, in develop

Wave B:
- T4 (S4) done, in develop
- T5 (S5) done, in develop
- T6 (S6, S7, S13) done, in develop

Wave C:
- T7 (S8, S18) done, in develop: integrated OpenCode agent; the resource monitor is still pending

## Log

- L1 (2026-12-25, user, verbatim): "vamos con la siguiente tanda".
- 2026-12-25: not started yet: the running terminal service is from another version, so the new CLI cannot spawn until every terminal and window is closed.
- 2026-12-25 (user): "Sos el orquestador. Lanzá la ola A de odd/tasks/batch-2.md". Three workers spawned from 7789296.
- 2026-12-25 (user, verbatim): "Encargate de las otras olas. Preguntame ahora todo lo que esté pendiente y encargate del resto vos". Answers recorded under Specs.
- 2026-12-25 (user, verbatim): "Podes detenerte si algo requiere reiniciar el ide".
- 2026-12-25 (user, verbatim): "quiero que los subagentes de un orquetstador se puedan contraer para no mostrar todos".
- 2026-12-25: wave A integrated. Conflict in ui/terminals.rs solved by keeping both exports. Verifier found the task list errors blamed on the terminal service and an overflow; both fixed. Native review of 433c570..HEAD (risk, resilience, reliability) approved, advisories in S11. Nothing of wave A was seen on a screen.
- 2026-12-25 (user, verbatim): "quizas mas que workspaces se podrian llamar work branches o algo asi" (screenshot of the Workspaces block), then "Vamos con sessions".
- 2026-12-25 (user, verbatim): "Tambien quiero que se pueda contraer este menu", "contraer por ejemplo proofview para no mostrar los subagentes" (screenshot of the Terminals panel), "Y uno de estos por sesion, no por agente" (screenshot of the rail).
- 2026-12-25 (user, verbatim): the request quoted in S13.
- 2026-12-25 (user, verbatim): "Saca este simbolo el principal" (screenshot of the orchestrator row).
- 2026-12-25 (user, verbatim): "ahhi termino el otro agente. Aun no implementaste que los reportes lleguen al orquestador?".
- 2026-12-25 (user, verbatim): "corregi el error de que no te llegan los reportes, quiero que cuando terminan de trabajar siempre envien un reporte".
- 2026-12-25: T6 verified: blockers B1 (invisible characters reach the approval list) and B2 (a redeclare during a run shows the unapproved line as running), fix on fix/command-approval. Advisories for T10: no log size cap (1.9 GB in 1 s), a hung first run blocks every queue, the store is not revalidated on load, protocol folders not canonical, a recreated worktree keeps approval, a killed service leaves the run unowned. Trade-off for the user: any same-user process can approve over the socket; README and a service comment claim otherwise.
- 2026-12-25 (user, verbatim, with a screenshot marking the terminal tab bar and the session list): "Quiero que ahora una session tenga todas las ventanas de terminales unificadas, o sea, que las puedas ver arriba y te permita ver el worktree y el diff con un simple alt + num".
- 2026-12-25 (user, verbatim): "quiero que se pueda configurar un agente por defecto al crear una sesion para que se abra primero, puede ser de terminal como claude codex, pi, etc.. o integrado del IDE cuando tengan soporte".
- 2026-12-25 (user, verbatim): "Quiero que el orquestador pueda eliminar los worktrees que ya no tienen uso".
- 2026-12-25 (user, verbatim, with a screenshot): "elimina esto. Se deben enviar solos".
- 2026-12-25: T13 and T15 approved in native review; T15 verified, no blockers. Advisories for T10: a running or queued declared command does not keep its worktree from removal; terminals are asked once, before the Git checks; a branch name wins over a folder name; the explorer of another terminal lists its launch folder, not the worktree root; dragging a tab on a family bar has no test; a fixed 200 ms wait in the explorer test.
- 2026-12-25: T13 and T15 approved in native review; T15 verified, no blockers. Advisories for T10: a running or queued declared command does not keep its worktree from removal; terminals are asked once, before the Git checks; a branch name wins over a folder name; the explorer of another terminal lists its launch folder, not the worktree root; dragging a tab on a family bar has no test; a fixed 200 ms wait in the explorer test.
- 2026-12-25 (user, verbatim): "continuia". T10 and T14 spawned together; T10 also takes the two advisories of the final T16 review (a timing-dependent test of the quiet time; no captured real screens as fixtures).
- 2026-12-25 (user, verbatim): "Quiero que el diff de las otras terminales de la sesion quede precargado en ram asi no toma tiempo volver a calcularlo".
- 2026-12-25 (user, verbatim): "Podes mostrar uno viejo y que mientras se recalcule el nuevo, pero que siempre se vea algo".
- 2026-12-26 (user, verbatim, with a screenshot): "me figuraba esto en el chat", then "Si" to submitting orchestrator messages to its own workers.
- 2026-12-26: T10 and T18 approved in native review and verified, no blockers. Left: a new agent in a worker tab still counts as the worker; the sender of send is not verified; held messages are invisible and lost with the service; an older CLI says a submitted message was left; log cap only while running; task add fails without git. Four product decisions of T10 pending (hung first run, recreated worktree approval, killed service runs, dismissals in memory). Not merged into develop: another agent has uncommitted work in the main checkout.
- 2026-12-26 (user, verbatim): "lanzá T7".
- 2026-12-26 (user, verbatim, with a screenshot of the diff panel): the request quoted in S23.
- 2026-12-26 (user, verbatim): the requests quoted in S24, S25 and S26.
- 2026-12-26 (user, verbatim): the request quoted in S27.
- 2026-12-26 (user, verbatim): the three messages quoted in S28.
- 2026-12-26 (user, verbatim): "Me refiero a que el de la barra lateral es lo mismo que el panel de sessions", "Esos alternar, la terminal del footer no la toques".
- 2026-12-26 (user, verbatim): the request quoted in S29.
- 2026-12-26 (user, verbatim): the two messages quoted in S30.
- 2026-12-26 (user, verbatim): the requests quoted in S31 to S34.
- 2026-12-26 (user, verbatim): the request quoted in S35.
- 2026-12-26 (user, verbatim): "por repo".
- 2026-12-26 (user, verbatim): the request quoted in S36.
- 2026-12-26 (user, verbatim): the request quoted in S37.
- 2026-12-26 (user, verbatim): "Tiene que transmitir una sensacion de un espacio propio a medida y bien cuidado".
- 2026-12-26 (user, verbatim): "Agrega mas temas de colores tambien".
- 2026-12-26 (user, verbatim): the request with the screenshot quoted in S30.
- 2026-12-26 (user, verbatim): the request quoted in S38.
- 2026-12-26 (user, verbatim): the request quoted in S39.
- 2026-12-26 (user, verbatim): the request quoted in S40.
- 2026-12-26 (user, verbatim): the request quoted in S41.
- 2026-12-26 (user, verbatim): the request quoted in S42.
- 2026-12-26 (user, verbatim): the requests quoted in S43 to S46.
- 2026-12-26 (user, verbatim): the request quoted in S47.
- 2026-12-26 (user, verbatim): the request quoted in S48.
- 2026-12-26 (user, verbatim): the requests quoted in S49 and S50.
- 2026-12-26 (user, verbatim): the request quoted in S51.
- 2026-12-26 (user, verbatim): "reemplaza los iconos".
- 2026-12-26 (user, verbatim): the request quoted in S53.
- 2026-12-26 (user, verbatim): the request quoted in S54.
- 2026-12-26, follow-up to S8 and S18. User request, verbatim, "Quiero agregar el soporte integrado de claude antigravity codex y pi". The integrated profiles now include all four alongside OpenCode. The [setup guide](../../README.md#integrated-agents) lists the required local programs. The service accepts a named profile and an optional initial prompt for Only AI. Existing OpenCode sessions still use their original identifier. Tested with fake ACP programs and headless windows. Signed-in sessions with the four new agents and Windows remain unverified. The resource monitor and Claude Code’s separate `/ide` bridge remain outside this change.
- 2026-12-26, follow-up to S18. The default picker shows each agent once with its logo. A separate recommended switch selects integrated mode. Selecting the same agent again restores the shell.
- 2026-12-26, follow-up to S3. User request, verbatim, "No en ese sentido, sino que cuandoo esta activo el orquestador define y organiza las tareas pensando en como paralelizar para hacer swarms de agentes". [Parallel planning](../../README.md#the-task-list) gives the terminal orchestrator a standing instruction to plan independent batches, record dependencies, spawn available work and verify reports. The user sends the draft. The mode is scoped to that process.
- 2026-12-26, follow-up to S18. The default mode controls both + menus. Removed the independent agent filter from Settings and first run. Existing exclusions are ignored. The integrated menu identifies missing adapters.
