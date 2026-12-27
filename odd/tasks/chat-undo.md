# Chat /undo and text hitbox

Branch `feat/undo`. Delivery: local commits, no push. Tests: `./flint test --locked -p pr00fview-core -p verify-core -p pr00fview` (command `test`), lint: `make lint` (command `lint`), both through `pr00fview --agents command run <label> --wait`.

## Specs

- S1: "El undo tiene que abrirte un menu para volver atras en el chat, con flecha arriba y abajo te moves, arriba para ir al pasado". `/undo` in the integrated chat opens the menu over the conversation; Up goes to older prompts, Down to newer ones. Enter goes back to before the selected prompt, Esc closes without changes.
- S2: "que salga en grande en medio legible el seleccionado y el posterior y previo en chico menos opacos arriba y abajo". The selected prompt is large, centred and readable; the previous one sits above and the next one below, smaller and more transparent.
- S3: "que sea animada la rotacion". Moving the selection is an animated rotation.
- S4 (assumption): only the conversation goes back, files are left as they are, and the menu says so. The text of the rewound prompt returns to the input box.
- S5: the agent really forgets what was rewound. Offer only prompts listed in `Conversation::checkpoints`. An agent with none (OpenCode, Antigravity) says it cannot go back.
- S6: "quiero que agrandes la htiboox del contenedor de texto hay parte que pone puntero de texto pero si haces click no selecciona el texto". Everywhere the chat input shows the text cursor, a press places the caret and a drag selects. Buttons keep working.

- S7: the menu is "un recuadro flotante apenas mas grande que el contenedor de texto, de su mismo ancho y que flote sobre el". Unfocusing the box keeps the arrows, Enter and Esc working.
- S8: no "Attachments: 0" cards. A prompt that is only a Pr00fview notice is not offered.

## Contract (commit 4550228)

- `Happened::Checkpoint(id)`: the adapter reports the agent's id of the point before the last prompt. `id` is whatever that agent needs to go back there.
- `Conversation::rewind(at) -> Option<String>`: only when ready with no pending ask; drops the entries from `at` and returns the id.
- `AgentCommand::Rewind { tab, at }`: `at` is the entry index of the prompt. The stub arm is in `terminal/service/integrated.rs`.
- Verified agent support: Claude Code 2.1.357 `--resume <session> --resume-session-at <message uuid>` in print mode (checkpoint = uuid of the last assistant message before the prompt; the first prompt means a fresh session; do not use `--rewind-files`). Codex 0.180.0 app-server `thread/revert {threadId, beforeTurnId}`. Pi RPC `fork {entryId}` and `get_fork_messages` (`/usr/lib/pi-coding-agent/docs/rpc-commands.md`).

## Tasks

- T111 (S4, S5) adapters and service; branch `feat/undo-agents`; surfaces `crates/adapters/`, `crates/core/`; pending.
- T112 (S1, S2, S3, S4, S5) carousel menu; branch `feat/undo-ui`; surfaces `crates/app/`, `README.md`; pending.
- T110 (S6) hitbox; branch `feat/undo-ui`; same worker as T112; pending.
- T116 (S4, S5) follow-ups; branch `fix/undo-followups`; inline.

## Log

L1 (2026-12-26): "El undo tiene que abrirte un menu para volver atras en el chat, con flecha arriba y abajo te moves, arriba para ir al pasado, que salga en grande en medio legible el seleccionado y el posterior y previo en chico menos opacos arriba y abajo, que sea animada la rotacion" / "tambien quiero que agrandes la htiboox del contenedor de texto hay parte que pone puntero de texto pero si haces click no selecciona el texto"
L2 (2026-12-27): "Attachment 0 es un bug, el menu deberia ser un recuadro flotante apenas mas grande que el contenedor de texto, de su mismo ancho y que flote sobre el y sumado a eso, cuando desselecciono el contenedor de texto deja de funcionar, deberia seguir dejandome desplazarme" / "el contenedor de texto aun tiene partes que clickeo con puntero de texto y no me selecciona para escribir". Cause of the second: the press beside the text did not call prevent_default, so the root view took the focus back.
L3 (2026-12-27, task 116): "record a checkpoint correctly after a failed Claude rewind; keep the user draft when a rewind is refused; confirm the Codex paginated historyMode behavior against the installed CLI; replace the real 30 s sleep in its test if possible". Codex 0.180.0 probed with an isolated CODEX_HOME and no model call: `thread/start` without `historyMode` reports `paginated`; sending it requires the `experimentalApi` capability; `thread/revert` is accepted without it (a thread with no turn answers `no rollout found`). Reverting a real turn was not tried. The box now changes only when `Conversation::rewinds` grows. `PR00FVIEW_REWIND_WAIT_MS` shortens the wait for a rewind.
