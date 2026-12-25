# Notes on a diff, sent to an agent

Objective: write notes on lines of a diff and leave them, together, in the prompt of a chosen agent. Status: authorized on 2026-12-25 (L4); T1 to T6 done; merged into `develop` (L10). Order: 1 of 6; `pr-feedback.md` and `compare-attempts.md` build on it. Branch: `feature/diff-notes` from `develop`.
Delivery: ask-on-risk. Runner: focused `./flint test --locked -p <crate> <filter>` while iterating, `make ci` before publishing.

## Specs

Requested: "Redacta en odd todo lo que agregarías." The proposal it refers to: "Notas en el diff que van al agente. Marcás líneas, escribís "esto rompe el invariante X" y llega al prompt con archivo, línea y fragmento." Everything else below is a proposed assumption until the user accepts it.

- S1 Write: select one or more lines of one side of a diff and add a note. Enter saves, Shift+Enter adds a line, Escape cancels. A note can be edited and deleted.
- S2 Where: the diff beside a terminal first, then the comparison of **Git changes** (working changes, commits and pull requests). Read-only comparisons accept notes too: a note never edits the file.
- S3 Anchor: a note keeps the file, side, line range and the text of those lines. When the diff changes, it follows its text if that text appears exactly once in the file; otherwise it is marked **Outdated** and keeps the original text. It is never moved to a guessed line. Exception (L7): a covered `.env` value replaced by one of the same length is not noticed.
- S4 Send: **Send notes to…** lists the running agents, with those in the diff's folder first. All the unsent notes of that diff go in one message, each with file, lines, fragment and note.
- S5 Never submitted: the message is left in the prompt and the user presses Enter, as with `pr00fview --agents send`.
- S6 Refusals: sending keeps the current rules and says the reason: no agent there, the agent is waiting for a reply, its program does not accept pasted text as one block, or over 16 KiB. A refused note stays unsent. Nothing is cut silently.
- S7 Covered values: the fragment of a line whose value is covered in the diff (`.env`) is sent covered, never in clear.
- S8 After sending: a note says **Sent** and stays until the user resolves or deletes it. "Sent" means left in the prompt, not that the agent read it or fixed anything.
- S9 Kept: notes survive closing the app, in private files of the user's state folder, one per project folder, never inside the repository.
- S10 Evidence: a note, or an agent's claim that it solved one, never changes a verdict.

Out of scope: publishing notes as comments of a pull request, replies in threads, starting a new agent from the notes.

## Tasks

- T1 S1 S3 S7: domain in `crates/core/src/domain/`: note, anchor, following its text, and the message built from several notes. Pure, tested without a window. Inline. Done: a128d8f. Risk: none.
- T2 S4 S5 S6: a delivery from the window to a chosen terminal, in the terminal service. Reuse the checks of `Service::tell` instead of copying them. Inline. Done: 62f214c. Risk: item 3 (messages between window and service).
- T3 S9: port and adapter that store the notes, following the drafts (`ports/drafts.rs`, `adapters/src/drafts.rs`). Inline. Done: a128d8f. Risk: none.
- T4 S1 S2 S4 S8: notes in the diff beside the terminal (`ui/terminal_diff.rs`), which already has line selection. Depends on T1 to T3. Inline. Done: the commit that adds `ui/notes.rs`. Risk: none.
- T5 S2: the same notes in the comparison of **Git changes** (`ui/navigation/git.rs`). Depends on T4. Inline. Done: same commit as T4. Risk: none.
- T6: README, shortcuts in the keymap and both languages. Inline. Done: same commit as T4. Risk: none.

T1 to T4 are the first usable version.

## Acceptance

- Two notes on two files reach the agent as one paste, in file and line order, and nothing is submitted.
- An agent that is waiting for a reply receives nothing and the notes stay unsent.
- Lines added above a note move it; editing its lines marks it **Outdated**.
- A note on a covered `.env` value does not contain the value.
- Notes are there after a restart, and `git status` does not list them.

## Design notes

- `Command::Paste` goes to the tab on screen and checks neither the agent's state nor bracketed paste, so it is not enough for S6. `Service::tell` has the checks but requires a sending terminal, and signs as an agent; notes come from the user and need their own heading.
- The agent questions travel as JSON beside the versioned protocol (`wire::VERSION`). Adding one may not need a version change, which would leave running terminals out of reach after an update. T2 must confirm what a service of the previous version answers and show that case as a refusal.
- `claude-ide.md` S10 also sends lines to Claude Code, through its own protocol. This one works with every recognized agent and does not depend on it.

## Open points

- None. The shortcut is `Ctrl+Shift+N` (`add-note`).

## Log

- L1: 2026-12-24, original requests, verbatim: "Compara este IDE con el IDE Orca y decime que  poodríamos agregar" and, after the comparison, "Redacta en odd todo lo que agregarías."
- L2: 2026-12-24, reference: [Orca, Annotate AI Diff](https://orca.dev/docs/review/annotate-ai-diff), read but not tried. It batches comments on purpose, keeps them pinned through edits and lets the user resolve them. Taken from it: S3, S4 and S8. Different here: the message is never submitted.
- L3: 2026-12-24, read in the code: `Service::tell`, `letter`, `Command::Paste` and the selection of `terminal_diff.rs`. No code was changed.
- L4: 2026-12-25, user, verbatim: "Vamos con eso", in answer to the proposal to start with this plan. It authorizes T1 to T6.
- L5: 2026-12-25, T1 to T3. An earlier terminal service ignores the notes command in silence, so `wire::VERSION` stays at 2 and the window says after 4 seconds that nobody answered.
- L6: 2026-12-25, T4 to T6. Tests were written beside the code: RED was not observed before it. Limits: in **Git changes** only the new side takes notes, because its old side has no selection; two copies of the app on one folder overwrite each other's notes; the interface was tested in headless windows, not looked at on a screen.
- L7: 2026-12-25, independent check of S1 to S10: S3 and S7 failed, both on `.env` files. Fixed, the domain rules with tests seen failing first: a renamed `.env` (`git mv .env env.sample`) kept its value in clear in a note of **Git changes**; the last line of a value could keep a character; covered lines without a name could be followed to others that look the same; `Ctrl+Shift+N` was taken after a click that shows nothing selected; a deleted file could take a note. Kept as a limit: noticing a covered value changed for one of the same length needs the value or a fingerprint of it on disk, and a short secret can be guessed from that. Also a limit: a note on staged lines edited again, or on unsaved text, is **Outdated** until the file on disk has them.
- L8: 2026-12-25, the recheck of L7 passed on 8ba4333. The app was then looked at in an isolated session without a screen (real terminal service, sample notes, no agent running): in a narrow panel an outdated note lost its place and its buttons left the panel; fixed. Not tried: a real agent, a terminal service of an earlier version, Windows.
- L9: 2026-12-25, native review approved (risk, resilience and reliability; granted by the user), without blocking findings. Its warnings, fixed with tests seen failing first: notes that could not be read were not read again until a restart; pressing **Edit** dropped the text in the box. Documented: the diff beside the terminal lists a renamed `.env` as a new file, so it shows and notes its values in clear, as before this feature.
- L10: 2026-12-25, with the new version installed, a note of the user reached Claude Code whole, and the earlier terminal service did not take it, as expected: the note stayed unsent. User, verbatim: "corré make ci, mergealo a develop y pushealo".
