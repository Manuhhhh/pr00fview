# A worktree per agent

Objective: create a branch, its Git worktree and a terminal in it in one step, and remove them without losing work. Status: done on 2026-12-25; follow-ups in L13. Order: 2 of 6; `compare-attempts.md` depends on it. Branch: `feature/agent-worktrees` from `develop`.
Delivery: ask-on-risk. Runner: focused `./flint test --locked -p <crate> <filter>` while iterating, `make ci` before publishing.

## Specs

Requested: "Redacta en odd todo lo que agregarías." The proposal it refers to: "Worktree por agente. Crear rama, worktree y terminal en un paso, con limpieza segura." Everything else below is a proposed assumption until the user accepts it.

- S1 Create: **New worktree…** asks for a branch name and where it starts (the current commit by default, or a local or remote branch) and shows the folder before creating anything. The result opens as a workspace of the project's list with a terminal in it.
- S2 Folder: `<repo-parent>/<repo-name>-worktrees/<name>`, beside the repository. A taken name, folder or branch is refused with its reason; nothing is overwritten.
- S3 Agent: optionally one recognized agent is started by typing its command into the new terminal. No prompt is sent.
- S4 List: the worktrees of the repository are shown with branch, folder, changed files and the agent in them, including those created outside Pr00fview. Choosing one opens its terminal and diff.
- S5 Copied files: ignored files such as `.env` are not in a new worktree. The user can choose which to copy, by name, each time; none is copied by default.
- S6 Remove: removing asks first and names what would be lost: modified and untracked files, **ignored files**, commits that are on no other branch or remote, and running terminals. It never forces: with modified or untracked files it refuses.
- S7 Branch: removing a worktree keeps its branch. The main worktree, a locked one, and the one open in the window cannot be removed.
- S8 Trust: a new worktree is a new folder and follows **Trusted folders**. Creating one can run the repository's `post-checkout` hook, so in a folder that is not trusted the hook does not run without asking.
- S9 Failure: a creation that fails halfway says what was left behind and offers to remove only what this attempt created.

Out of scope: merging or rebasing, automatic cleanup, remote machines, sharing build folders between worktrees.

## Tasks

- T1 S2 S4: read the worktrees: port in `ports/git.rs` and adapter from `git worktree list --porcelain -z`. Inline. Done. Risk: none.
- T2 S1 S2 S8 S9: create a worktree and its branch, checking the repository as the other writes of `GitWrite` do. Inline. Done. Risk: item 2 (runs a hook of the repository).
- T3 S6 S7: what a removal would lose, and the removal. Its own commit. Inline. Done. Risk: item 1 (deletes files that Git cannot restore).
- T4 S1 S3 S4: the action, its form and the list in the interface. Depends on T1 and T2. Inline. Done. Risk: none.
- T5 S6 S7: the removal in the interface. Depends on T3 and T4. Inline. Done. Risk: none.
- T6 S5: copy the chosen ignored files, never following links out of the repository. Inline. Done. Risk: item 2 (may copy credentials).
- T7: README, including the advice of **Agents that coordinate**, and both languages. Inline. Done. Risk: none.

T1, T2 and T4 are the first usable version; until T5, a worktree is removed from a terminal.

## Acceptance

- Two agents in two worktrees show different changed files in `pr00fview --agents`.
- A worktree with an untracked file is not removed, and the file is still there.
- One with only ignored files names them before removing.
- A commit that exists only on that branch is still reachable after the removal.
- With an untrusted folder, a `post-checkout` hook that writes a marker file does not run unasked.
- Paths with spaces and with characters that are not ASCII work on Linux and Windows.

## Design notes

- `git worktree remove` refuses with modified or untracked files, but deletes ignored ones without a word. S6 has to look for them itself, just before removing.
- The build folder (`target`) starts empty in each worktree: the first build is a full one and takes disk space. The form should say so rather than share it, because two agents building in the same folder block each other.
- `.pr00fview/baseline/` belongs to each checkout. A worktree has the accepted statements of its commit, not later ones that were not committed.
- Terminals start with `Command::Launch { tab, cwd }`, which already accepts any folder. No protocol change is expected.

## Open points

None. The worktrees open from the lower sidebar, as recommended (L7).

## Log

- L1: 2026-12-24, original requests, verbatim: "Compara este IDE con el IDE Orca y decime que  poodríamos agregar" and, after the comparison, "Redacta en odd todo lo que agregarías."
- L2: 2026-12-24, reference: [Orca, worktrees](https://orca.dev/docs/model/worktrees), read but not tried. There every task has one; here it stays optional. It also links shared folders and has cleanup rules, off by default; both are left out.
- L3: 2026-12-24, a search of `crates/` found no worktree management. The README already advises one worktree per agent, made by hand.
- L4: 2026-12-25, user, after the list of what is left and the question "¿Arranco con `agent-worktrees`?": "dale, arrancá con agent-worktrees". Authorizes T1 to T7 on the branch; publishing is asked for apart.
- L5: 2026-12-25, decisions of the design. A port of its own (`ports/worktree.rs`), so the readers and writers of Git stay as they are. A creation adds the worktree without files, looks at the filters as seen from it, and only then writes the files: a repository's own filter would otherwise run on the way. Without trust no hook of the repository runs, and the form says so instead of asking. A detached worktree whose commits are on no branch, remote or tag is not removed: its commits would be lost.
- L6: 2026-12-25, T1 to T3 and the adapter of T6 in `cd31867`: 13 tests, RED first. Native review granted by the user (risk, resilience, reliability): approved, no blocking findings. Its warnings were fixed test-first where they held: a copied private file is created readable only by its owner and removed when the copy fails; the removal compares a fingerprint of the ignored files, not only their names; `undo` goes on when the folder is already gone; a hook runs outside the lock; a folder Git still lists counts as taken; configured hooks are turned off by name too. Left as they are: a partial clone without trust fails and says so; another process creating the same branch in the same instant.
- L7: 2026-12-25, the interface (T4 to T6): the button is in the header of **Workspaces**, and the list, the form and the question share one sheet. Four tests against a fake repository and terminal service.
- L8: 2026-12-25, asked by the user meanwhile and delivered apart on this branch: "quiero que en el diff cuando el archivo se commitea, desaparezca el recuadro de escribir nota si estaba abierto"; "Hay un bug visual en las terminales cuando se empieza a reducir el tamaño"; "El scroll de los archivos se rompe cuando llego al boton para desplegar los checks"; "el scroll se debe precalcular, y el render debe ser lo unico progresivo"; "Al modal este colocale color a los botones para que se distingan y de hecho poneel cancel a la derecha del accept".
- L9: 2026-12-25, tried in the real window over a disposable repository with a space in its path: created `eature/ñandú` with its `.env` and terminal, refused to remove a worktree with an untracked file, and removed the clean one after the question, keeping its branch. Not tried on Windows.
- L10: 2026-12-25, that trial found that the list was read from the folder just removed when the sheet had been opened from its terminal. Fixed test-first in its own commit and tried again. Commits: `cd31867`, `dcb0234`, `c121e1f` and that fix; the requests of L8 are in `2a7f2ae`. `make lint` and the 482 tests of the app pass; `make ci` is left for publishing.
- L11: 2026-12-25, an independent verifier found two ways to lose work, both fixed test-first: files written in the folder of a submodule that was not fetched, which Git deletes without a word, and another worktree inside the one removed. Fixed with them: a repository of its own in an ignored folder is named, the hook that only the start commit has is announced, and in a submodule the new folder is no longer placed among the files of Git. Left: a file marked `assume-unchanged` is named with the ignored ones instead of refused.
- L12: 2026-12-25, user: "cuando termine, mergealo a develop y pushealo" and "reinstalá pr00fview cuando termines".
- L13: 2026-12-25, native review of `cd31867..c40dd8d` granted by the user (risk, resilience, reliability). One blocking finding, fixed test-first in `8243090`: the close question kept its choice by position, so it moved when an agent stopped. Approved after it. `make ci` passes on `8243090`: 1404 tests; an earlier run failed once in `entry_with_theorems_the_spec_does_not_declare_is_a_miss`, which this branch does not touch and which passed in 9 repetitions; its cause is not known. Follow-ups, none blocking:
  - Fixed (L14): Closing the sheet while a removal runs hides why it failed, and its terminals are already closed; a creation that fails then does not offer to remove what was left.
  - A program that keeps writing ignored files makes the removal answer "it changed" until it is stopped by hand.
  - Fixed (L14): The note box also closes when its file is renamed, and drops the text being written.
  - Asking about a removal reads the ignored files twice, slow with a large build folder.
  - A configured hook whose name has `=` is not turned off by name, only by event; a hooks folder that is a link is not announced.
  - When the ignored files cannot be read, the form does not say so.
  - The tests of the sheet wait fixed times.
- L14: 2026-12-25, user, after "¿Querés que arregle los dos primeros pendientes, el error que no se ve al quitar un worktree y la nota que se pierde al renombrar?": "dale". Both fixed test-first on `fix/worktree-results`. A removal that was confirmed goes on when the sheet is closed, and a failure is told outside it; what a creation left is offered by the next sheet of that folder. The note box follows a renamed file.
