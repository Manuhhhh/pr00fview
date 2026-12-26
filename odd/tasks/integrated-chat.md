Improve the integrated chat, following the references (Claude desktop app). Claude Code first.
Branch `feat/integrated-chat`; delivery `ask-on-risk`; tests with `./flint test --locked -p <crate> <filter>`.

## Specs

- S1: "Hay que mejorar mucho el chat integrado." Layout as in the reference screenshots: centered column, user messages as bubbles on the right, a rounded composer with the controls under it, a greeting on an empty conversation. The composer placeholder reads "Type / for commands".
- S2: Agent messages are shown as Markdown (bold, inline code, lists, code blocks), as in the third reference.
- S3: Consecutive tool calls collapse into one line such as "Ran 2 commands >", which opens to show each one.
- S4: "Que puedas usar comandos tambien, resume, new, etc": typing `/` lists commands. `/new` and `/clear` start a new conversation in the same tab. The agent's own slash commands are listed and sent to it.
- S5: `/resume` lists past Claude Code conversations of the folder and continues the chosen one, showing its history.
- S6: Model, effort and permission mode are shown under the composer and can be changed. Assumption: no mode that skips permissions is offered.

- S7: "Que el nivel de permissions se pueda configurar tambien en config y en lets personalize your experience". Assumption: the level of the footer Permissions button.

- S8: "que esto se pueda activar a mitad del trabajo y se aplique para futuros prompts" (screenshot: the "Parallel planning" switch, disabled with "Wait for the agent to be idle.").

- S9: "quiero que cuando esta integrado, se pueda ver el usage dentro del chat y haya un boton para elegir el modelo". The model button belongs to S6.

- S10: "UNa terminal puede cambiar de rama y eso reflejarse arriba?" / "solo cuando la creas, cuando switcheas en medio no se actualiza".

- S11: "quiero que si se coloca en progreso una tarea de unn batch posterior a uno que no esta 100% marcado como doone, que pr00fview le de un recordatorio al agente".

- S12: "[screenshot: Parallel planning switch] el parallela planning sumalo al integrado cuando esta activo, solo dejalo en tasks cuando no lo esta". Approved: "Dale la capacidad" (integrated agents may spawn workers, write to them and receive their reports).

- S13: "agrega al chat integrado la posibilidad de adjuntar archivos o pegar imagenes con ctrl+v".

## Tasks

- [x] T1 S1 inline (Pr00fview task 28) commit 4f3c6d1
- [x] T2 S2 inline (task 29) commit 4f3c6d1
- [x] T3 S3 inline (task 30) commit 4f3c6d1
- [x] T4 S4 inline (task 31) commit 751f779
- [x] T5 S5 inline (task 32) commit 751f779
- [x] T6 S6 inline (task 33) commit 751f779
- [x] T7 S7 inline (task 34) commit ec1fa1d
- [x] T8 S8 inline (task 35) commit 9ada601
- [x] T9 S9 inline (task 36) commit 751f779
- [x] T10 S10 inline, commit 30e4d01 (RED: test did not compile without poll_outside)
- [x] T11 S11 inline (task 37) commit 2e99f23
- [x] T12 S12 inline (task 39) commit 1f4e411 and its fix
- [x] T13 S13 inline (task 40) commit 1f4e411 and its fix

## Log

- L1 (2026-12-26): "Hay que mejorar mucho el chat integrado. Te doy referencias: [3 screenshots: current chat, Claude new session, Claude conversation] Que puedas usar comandos tambien, resume, new, etc....."
- Assumption: voice, attachments and `/` commands for Codex, Pi and OpenCode are not part of this first pass.
- L2 (2026-12-26): "Que el nivel de permissions se pueda configurar tambien en config y en lets personalize your experience"
- L3 (2026-12-26): "[screenshot: Parallel planning switch] que esto se pueda activar a mitad del trabajo y se aplique para futuros prompts"
- L4 (2026-12-26): "Por cierto, quiero que cuando esta integrado, se pueda ver el usage dentro del chat y haya un boton para elegir el modelo"
- L5 (2026-12-26): "UNa terminal puede cambiar de rama y eso reflejarse arriba?" "pero creo que solo cuando la creas, cuando switcheas en medio no se actualiza"
- L6 (2026-12-26): "quiero que si se coloca en progreso una tarea de unn batch posterior a uno que no esta 100% marcado como doone, que pr00fview le de un recordatorio al agente"; "reinstala cuando termines"
- 2026-12-26 verification: findings 1-11 fixed in ebe5b6d; suites of the three packages and lint passed.
- L7 (2026-12-26): "[screenshot] el parallela planning sumalo al integrado cuando esta activo, solo dejalo en tasks cuando no lo esta"
- L8 (2026-12-26): "Dale la capacidad, tambien agrega al chat integrado la posibilidad de adjuntar archivos o pegar imagenes con ctrl+v"
- 2026-12-26 verification of 1f4e411: stuck switch, lost prompt, /resume instruction, tell to an integrated agent, text beside an image and Enter before the image was saved: fixed. The shared attachments folder is documented. /resume, Ctrl+V and early Enter have no test of their own. Visual check not done.
