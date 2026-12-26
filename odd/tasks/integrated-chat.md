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

Round 2 (L9): "Make the integrated chat feel as good as the best desktop agent apps." Claude Code first; a missing capability is hidden or disabled with the reason, never faked.

- S14: A1 animated thinking with elapsed time; A2 progressive messages, partial Markdown without flicker; A3 per tool command, state and live time; A4 running subagents; A5 plan usage and reset times.
- S15: B1 visible, editable, removable message queue; B2 Ctrl+B to background; B3 pause; B4 Esc twice cancels ("press again to cancel"); B5 permission and effort change while running; B6 command permissions from the footer; B7 arrows and Enter; B8 question cards.
- S16: C1 Shift+Enter new line, Enter sends; C2 box grows then scrolls; C3 Ctrl+Left/Right move a word, never switch file tabs; C4 agent search; C5 effort slider.
- S17: D1 Markdown and LaTeX; D2 image path hover preview; D3 Ctrl+click opens, Alt+click opens its location; E1 expanding scrolls but keeps the header; F1 outside click and Esc close popups without click-through; F2 context use, "Compacting...", compaction mark, manual and auto compaction, queued meanwhile.
- S18: "correji visualmente los iconos del chat como el + y la flecha arriba, que cuando esta chico se centren verticalmente y cuando esta grande tenga un margen cosistente del extremo inferior y lateral".
- S19: "tengo permissions en allow all y lo mismo. Los tools de mcp no deben chequear los permisos del agente orignal para pedir permiso o no y agrega al accept edits un YOLO mode para aceptar TODO". Replaces the S6 assumption. Assumption: agent questions and plan approval are not permissions and still wait.
- S20: "Quiero tambien que el chat integrado permita seleccionar texto".
- S21: "suma que el parallel planning de contexto al agente sobre usar worktrees y eliminar con pr00fview de manera segura los que no se usan".
- S22: "Parallel planning debe dar las instrucciones para que el agente use la integracion con worktrees de pr00fview para paralelizar e instrucciones para revisar y no llenar de ramas el entorno".
- S23: "si te envian un reporte y estoy escribiendo aca mismo, el reporte se pega en ell chat a mitad de mi mensaje, no podes dejarlo como en queue al menos en el de terminal y en el integrado que se envie sin pasar por mi texto?"
- S24: "y si arregla lo que me dijiste ahora": the follow-ups of review review-cd11ca0a31d1d120.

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
- [x] T14 S19, B5 mode only, B6 inline (task 41) commit 0771967
- [x] T15 S18 inline (task 42) commit 5a272bb; also C1 in tabs (Shift+Enter did nothing)
- [x] T16 S14-S16 first batch inline (task 43): A2 d75418f, C3 0e51bd9, A1/C2/B1/B4 a7fcb9c (C1 earlier in 5a272bb)
- [ ] T17 rest of S14-S17: A3 A4 A5 B2 B3 B5(effort/model) B7 B8 C4 C5 D1-D3 E1 F1 F2
- [x] T18 S20 inline (task 44) commit a65032c
- [x] T19 S21 inline (task 45) (RED: planning draft lacked the removal command)
- [x] T20 S22 inline
- [x] T21 S23 inline
- [x] T22 S24 inline (task 49)
- [x] T23 S14 A3 A4 A5 inline (task 46)
- [x] T24 S15 B2 B5 B7 B8 inline (task 47)
- [x] T25 S17 C4 C5 E1 F1 F2 inline (task 48)
- [x] T26 S17 D1-D3 inline (task 48)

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
- L9 (2026-12-26): round 2 request with requirements A1-F2 (S14-S17) and S18.
- L10 (2026-12-26): "puse accept edits y sigue preguntando"
- L11 (2026-12-26): S19 verbatim. Claude Code 2.1.357 accepts `set_permission_mode` without a restart (probed, no prompt sent).
- 2026-12-26: T14 and T15: verify-core terminal_service 85 passed, pr00fview 598 passed, lint clean, screenshots in headless sway (one line, four lines, YOLO). Risk: item 2 (permissions); no independent verifier or review run: pending. Reinstalled.
- L12 (2026-12-26): "Quiero tambien que el chat integrado permita seleccionar texto"
- L13 (2026-12-26): "suma que el parallel planning de contexto al agente sobre usar worktrees y eliminar con pr00fview de manera segura los que no se usan"
- 2026-12-26: an uncommitted fix of the previous session (Allow all never picks a lasting choice) verified and committed as fa2481d.
- 2026-12-26 A2 root cause: the CLI streams a text delta about every 20 ms and the service publishes every 16 ms; the window consumed its follow-the-end scroll before the Markdown read in the background made the message taller. Long silences are thinking, sent with empty text.
- 2026-12-26 protocol (Claude Code 2.1.357, control requests probed without a prompt): get_context_usage (totalTokens, maxTokens, isAutoCompactEnabled), get_usage (five_hour and seven_day utilization and resets_at), set_model, apply_flag_settings (effortLevel), set_max_thinking_tokens, background_tasks, stop_task answer success; accepted is not yet shown to take effect. pause is an unsupported subtype (B3). Not probed: /compact, AskUserQuestion answers, subagent events.
- 2026-12-26 T16, T18, T19 checks: pr00fview 604, verify-core terminal_service 85, pr00fview-core, make lint passed; headless sway screenshots with a fake claude. Selection highlight not seen on screen (no pointer in headless sway; covered by a test with GPUI mouse events). Risk: item 3 (additive wire fields `queued`, `since`, command `unqueue`); no independent verifier or native review run.
- 2026-12-26 native review review-cd11ca0a31d1d120 (e08f8c0..a65032c and docs; the whole branch exceeds the lens budget): approved, user granted. Follow-ups not fixed: queue drops a 21st prompt silently and loses all on agent failure (R1-001, R4-002, R4-003, R3-001); queued text has no byte bound (R1-002, R4-001, R3-002); editing a queued prompt can send it twice (R1-003, R4-005); the redraw loop can outlive the chat on screen (R4-004, R3-003); selection is not tied to a tab and dragging can stay on (R3-004, R3-005); Escape armed on one turn can cancel the next (R3-006).
- L14 (2026-12-26): S22 and S23 verbatim, then "y si arregla lo que me dijiste ahora".
- 2026-12-26 T20-T22 done (parent inline). RED/GREEN: planning text and paste over a typed draft (terminal_service). Follow-ups fixed; queue bounds, edit race and Escape across turns have tests, redraw loop and selection reset do not. Checks: pr00fview bin 604, terminal_service 86, pr00fview-core, make lint. Not reproduced: a report itself landing mid-message (tell_reports already waits for an empty prompt); the unguarded pastes were planning and tell. Risk: item 4 (ordering).
- 2026-12-26 review review-a470c59f9b863cc1 approved. Fixed its two regressions (second edit lost the first prompt; queue unbounded while starting) and a paste after Enter counted as the user writing. Left: ticker may stay still on return if no update arrives; no test for the tell refusals.
- 2026-12-26 T23 S14 A3 A4 A5 done (inline, task 46). Protocol verified on 2.1.357 with a haiku probe: subagents run past the result and Claude then opens a turn by itself, which the adapter dropped (and denied its permissions); limits come in rate_limit_info.unifiedWindows, so none was shown before. Claude only: other agents report no subagents or limits, and nothing is shown for them. Screenshot with a fake claude. Risk: item 3 (additive wire fields since, took, subagents, resets).
- 2026-12-26 T24 S15 B2 B5 B7 B8 done (inline, task 47). Verified on Claude Code 2.1.357 with a haiku probe: background_tasks moves the running command, set_model and apply_flag_settings change the same turn, AskUserQuestion takes answers in updatedInput (multi joined by commas, free text too). Claude only; OpenCode, Codex and Pi ignore them and Ctrl+B says why. Enter allows a permission only after an arrow. B3 pause stays unsupported by the protocol. Risk: item 2 (answering asks) and 3 (additive wire commands).
- 2026-12-26 T25 C4 C5 E1 F1 F2 (inline, task 48). Probe on Claude Code 2.1.357: "/compact" sent as a user message compacts and reports status compacting and compact_boundary with tokens. Auto compaction off is unsupported here: apply_flag_settings autoCompactEnabled left get_context_usage unchanged, so no switch is offered. Screenshots: compacting, mark, queued message, effort slider. Not seen on screen: agent selector search (unit test only), outside click and drag on the slider (headless sway sends no pointer).
- 2026-12-26 T26 D1-D3 (inline). D1 partial: pulldown-cmark math events read as Unicode (no typesetting, no new crate), also in Markdown previews; screenshot checked. D2 and D3 cover message text, code blocks and own prompts, not tool rows; reuse core pointed() and the terminal resolver. Unit tests only for D2 and D3: headless sway sends no pointer.
