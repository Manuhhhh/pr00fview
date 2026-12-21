# proofview

GPUI app for human review of AI-written Rust: shows each function next to the
Lean (Aeneas) theorems that state its contract.

- `crates/core` (`proofview-core`): dependency-free domain rules, ports and use cases, tested with fakes.
- `crates/adapters` (package `verify-core`): Rust and Lean scanners, the Aeneas/Lean check runner and the filesystem.
- `crates/app` (`proofview`): composition root, CLI, and the GPUI review window in `src/ui/`.

Dependencies point inward: `app` → `core`, `adapters`; `adapters` → `core`; `core` → nothing. Check with `cargo tree -p proofview-core`.

Open a workspace and let Proofview find the files:

    cargo run -p proofview                # asks for a folder
    cargo run -p proofview -- ../bevy     # opens that folder directly

A workspace follows one convention: Rust files in `src/**/*.rs` and Lean specs directly
in `verification/*.lean`. Every Rust file is listed in a side panel; the Aeneas module is
the file name (`mod.rs` uses its directory name) and each file is linked against all the
Lean specs. Use **Abrir…** in the toolbar to switch workspace.

Or review one pair of files against an explicit module:

    cargo run -p proofview -- ../bevy/src/sim/grid_index.rs ../bevy/verification/GridBounds.lean grid_index

## Review window

Use `1` for Rust, `2` for both panes or `3` for Lean. The combined view stacks
the panes in narrow windows. Click a Rust function declaration or a function
heading in the contracts pane to reveal its counterpart. The up and down
arrow keys move through functions in source order.

The margin and footer describe functions. A filled circle means a name match,
an open circle means no contract was found, and `!` means at least one linked
proof contains `sorry`. These groups are mutually exclusive. The window does
not run Lean or assess whether a contract is sufficient.

Press `c` to turn syntax colors on or off. Off is the monochrome look; the rest of
the window is always monochrome.

Press `e` to edit the open Rust file in place of the source pane. While editing,
every key types or moves the cursor (`c`, `v`, `1`–`3` and the arrows included) except
`Esc`, which leaves edit mode and keeps the draft; `e` returns to it. Undo is `Ctrl+Z`,
redo `Ctrl+Shift+Z` or `Ctrl+Y`. The heading shows `modificado` while the draft differs
from the text opened or last saved. Opening another file or workspace discards an unsaved
draft and says so in the footer.

`Ctrl+S` (`Cmd+S` on macOS) saves a snapshot of the draft to the open Rust file, never to
Lean. A successful write updates the next save's baseline even if you keep typing or undo
while it runs. The footer says `Guardado` if that snapshot can also be reloaded. If the
reload fails or returns different text, the footer says why and the previous review stays
on screen as stale. Reopen the file to load the current disk contents.

Only existing regular `.rs` files can be saved; symlink files are refused. In workspace
mode, the destination directory must resolve inside the open workspace, so a linked `src`
cannot send a save outside it. Explicit file mode still saves a regular `.rs` file without
a workspace; these rules do not restrict read-only review.

The save is atomic (temp file in the same directory, synced, then renamed; permissions
kept). If a save is refused, the footer gives the reason and the draft is kept. This also
happens if the disk text differs from the baseline or the file cannot be read or written.

A dirty draft makes run verdicts stale (`~`); a run checks disk, not the draft. After a save,
press `v` or **Verificar** to check again. Saving never starts a run. A save and a run cannot
overlap: requests made while the other operation is in progress are ignored, not queued.

Editing limits: plain text (no syntax colors), no line wrapping and no line numbers.

## Extensions

Extensions color the Rust source and the Lean theorem statements. The format is a
folder with `*.sublime-syntax` grammars and optional `*.tmTheme` themes at its top
level, loaded with [`syntect`](https://crates.io/crates/syntect) (pure-Rust regex
backend, no C dependency). JSON `.tmLanguage.json` grammars are not supported.

    proofview --install extensions/lean4

copies the folder into the extensions directory, prints where it went and exits with 0.
It exits with 1 and an error on stderr when the folder has no `.sublime-syntax` or
`.tmTheme` file, when the destination already exists, when the folder is a symlink or
when a file is larger than 2 MiB. Symlinks and other non-regular files inside it are not
copied. To remove or update an extension, delete its folder.

The extensions directory is `$PROOFVIEW_EXTENSIONS` if set, else
`$XDG_CONFIG_HOME/proofview/extensions`, else `~/.config/proofview/extensions`. Every
immediate subfolder is one extension, and the installed set is read the first time a
file is reviewed after the app starts.

- The language comes from the file extension (`rs`, `lean`). Rust has a built-in grammar;
  an installed grammar for the same extension replaces it. Lean has none, so Lean stays
  uncolored until an extension such as `extensions/lean4` is installed.
- Colors come from the last `.tmTheme` found (sorted by path), else from the built-in
  `base16-eighties.dark`. Only foreground color, bold and italic are used; backgrounds
  are ignored.
- A missing grammar, a broken file or a theme error never fails a review: that text stays
  uncolored and a broken extension is reported once on stderr.
- `extensions/lean4` holds the Lean 4 grammar from [sharkdp/bat](https://github.com/sharkdp/bat)
  (MIT or Apache-2.0; see its `NOTICE.md`). Grammars are data and are never executed.

## Development builds

The workspace sets `[profile.dev.package."*"] opt-level = 3`, so dependencies are
optimized in dev builds. `syntect` loads grammars and matches regular expressions, which
is expensive unoptimized; your own crates keep fast, debuggable builds.

## Verification states

The review window never verifies on its own. Press `v` or the **Verificar** button; opening a workspace or a file only re-reads the last run. A run happens on the background executor with a 15-minute timeout, uses the opt-in result cache (`check_blocking_cached`) and ignores a second request while it is running.

It is available only when the workspace root holds `src/sim/grid_index.rs`, `verification/GridBounds.lean`, `verification/check.sh`, `verification/extract.sh` and `.aeneas`. Otherwise the button is disabled and the footer says `Verificación no disponible: falta <item>`. Single-file mode has no workspace and is unavailable.

| Glyph | Label | Meaning |
|-------|-------|---------|
| `?` | Sin verificar | No run has judged this theorem. |
| `✓` | Probada | Proved in the last run, inputs unchanged. |
| `!` | Con sorry | `sorryAx` in the run, or a `sorry` the scanner found (kept even before any run). |
| `✕` | Fallida | Failed; the first line of its detail is shown. |
| `~` | Desactualizada | An input changed or the editor's draft or review does not match the run. On file open and run completion, `Run::verdicts_at` checks the inputs on disk. |
| `○` | Sin contrato | No linked theorem. |

A function shows the worst state of its theorems: Failed > HasSorry > Stale > Unverified > Proved. Each file in the side panel shows `✓ proved  ! sorry  ✕ failed  ? stale or unverified  ○ no contract` counters once the file has been analysed: the open file at once, the rest in the background when a run finishes. The footer states when the run finished (UTC), the cache outcome (Hit/Miss/desactivada) and the verdict counts. A proved theorem does not mean the contract is sufficient; reviewing that stays with you.

Glyphs are tinted as a reinforcement only (the glyph and label always say the state): `✓` green, `!` amber, `✕` red, `~` blue, `?` slate, `○` grey, in the footer counters, the file list, the function and theorem rows and the source margin.

The mapping lives in `proofview-core` (`domain::standing`, `application::standing`); the window only renders it.

## Statement changes

A proof says nothing about whether the contract still says what you reviewed. Proofview keeps a baseline of the statements you accepted and flags every theorem whose statement text no longer matches it. This is **separate from the verification states above**: it never changes `Probada`, `Fallida` or the counters, and it never says a theorem got weaker. Whether a changed statement is weaker, stronger or just different is a judgement for you (or for a Lean check, which this does not run).

Press `a` or **Aceptar enunciados** to accept the statements of the open file. It writes the baseline at once, with no dialog, and replaces any earlier one; the footer says how many were accepted. It accepts exactly the statements the window was showing. It needs a workspace: single-file mode shows `Enunciados no disponibles: sin workspace`.

Each theorem that is `Cambió`, `Nuevo` or `Sin base` has its own small **Aceptar** button, and so does each name under `Desaparecidos` (the first five; the rest are only counted). It accepts just that one: its entry in the baseline is replaced, added or, for a disappeared name, removed, and every other entry stays as it was. Without a baseline it creates one holding only that theorem, so the others stay `Nuevo`. There is no button for `Sin cambios` or `Ambiguo`: a repeated name has no single statement to accept. It is enabled under the same conditions as **Aceptar enunciados**, and it refuses (`No se pudo aceptar <nombre>: la base cambió desde la comprobación; vuelve a comprobar`) when the baseline on disk is no longer the one the window compared. `z` undoes it like any other acceptance.

Press `z` or **Deshacer aceptación (z)** to undo the last acceptance of the open file, one level only. Saving a new baseline keeps the one it replaces next to it as `<sha256 of the Rust path>.prev.txt`, so the undo survives closing the app. Undo puts that copy back and deletes it, so a second undo says `No se pudo deshacer: … nothing to undo`. If the file had never been accepted, undoing the first acceptance deletes the baseline and the file goes back to `Sin base`. If the current baseline was corrupt when you accepted, nothing is kept (accepting is how you recover from it) and there is nothing to undo. A corrupt `.prev` is reported with its reason and leaves the current baseline untouched. The button is enabled only with a workspace, a finished check, an acceptance to undo and nothing else running; the footer says `Aceptación deshecha`.

To take acceptances back, each theorem that is `Sin cambios` or `Cambió` (it has an entry in the baseline) has a small **Quitar** button that removes only its entry, and the toolbar has **Quitar todas las aceptaciones**, which needs confirmation: the first press turns the label into `¿Seguro? Quitar todas`, the second one runs it, and any other action, key, file or workspace change or new check disarms it. Removing the last entry leaves an empty baseline (every theorem `Nuevo`); removing all deletes the baseline and the file goes back to `Sin base`. Both use the same conditions and the same refusal when the baseline changed as **Aceptar**, keep what they removed as the `.prev` copy, and are undone by `z`; the footer says `Aceptación de <nombre> quitada` or `Aceptaciones quitadas`.

| Glyph | Label | Meaning |
|-------|-------|---------|
| `∅` | Sin base | Nothing accepted yet for this file. Not the same as unchanged. |
| `=` | Sin cambios | Same statement as the accepted one. |
| `≠` | Cambió | The statement changed. |
| `+` | Nuevo | No accepted theorem has this name. |
| `≈` | Ambiguo | The name appears more than once, so no single statement can be compared. |

The accepted state `=` is shown in green and the others (`∅`, `≠`, `+`, `≈`) in grey; they stay distinguishable by glyph and label.

A selector under the Lean heading, **Todos** / **Pendientes**, filters the theorem list. A theorem is pending when its statement is anything but `Sin cambios` (`Sin base`, `Cambió`, `Nuevo`, `Ambiguo`). With **Pendientes** the Lean pane lists only the functions with at least one pending theorem (functions with no contract are hidden), and each of those shows only its pending theorems; the function's own state is unchanged. `Desaparecidos` and the Rust pane do not change, and the filter never touches verification states or counters. `↑`/`↓` and the footer arrows walk the visible functions, and the footer reads `Función k de n (filtrado)`; if the selected function drops out (for example after accepting its last pending theorem) the selection moves to the nearest visible one. With nothing pending the pane says `Nada pendiente de aceptar`. The selector is enabled only when the statements check finished (otherwise everything is shown) and the choice is not saved between sessions.

Names that were accepted but are gone are listed as `Desaparecidos`. A rename shows as one disappeared and one new theorem; it is not inferred.

Statements are compared after removing Lean comments (`--` and nested `/- -/`) and collapsing whitespace, so reformatting or commenting never counts as a change. Any other edit does. A block comment that never closes is kept as written. The scanner cuts a statement at the first `:=`, even inside a comment; that limit is not handled here. Only column-0 `theorem` and `lemma` are scanned.

The baseline covers every theorem in the target's Lean files, linked to a function or not, and lives in `<workspace>/.proofview/baseline/<sha256 of the Rust path>.txt` (versioned, checksummed, written atomically, never followed through a symlink). A missing file is `Sin base`; an unreadable, corrupt or other-version one is shown as `Enunciados: <reason>`, never as unchanged. Like the result cache, `.proofview/` is trusted like the checkout: anyone who can write there can hide a change. Add `.proofview/` to the project's ignore file, or commit the baseline if you want to share it.

The comparison lives in `proofview-core` (`domain::statement`, `application::statements`) and the file store in `verify-core` (`baseline`); the window only renders it.

## Contract verification (`verify`)

`verify::check` runs the liquid-sim Aeneas/Lean check on a snapshot of its inputs and grades every theorem in `GridBounds.lean`.

### Quick path

1. `cargo test -p proofview-core -p verify-core`: offline suites with fakes and a fake checkout (no Lean needed).
2. `PROOFVIEW_FIXTURE_ROOT=$PWD/../bevy cargo test -p verify-core --test verify -- --ignored`: real fixture, needs the pinned toolchain in `../bevy/.aeneas`. Use an absolute path: `cargo test` runs from `crates/adapters`, so a relative `../bevy` points to the wrong folder.

### Status per theorem

| Status | Meaning |
|--------|---------|
| Proved | `check.sh` succeeded and `#print axioms` lists only `propext`, `Classical.choice`, `Quot.sound` (or none). |
| HasSorry | `sorryAx` appears among the transitive axioms. |
| Failed | `check.sh` failed or was killed, no evidence was printed, evidence is ambiguous (several lines for one theorem) or not Lean's exact whole-line format, a foreign axiom appeared, or the name is not a simple Lean identifier. Diagnostics are kept. |
| Stale | A snapshotted input is missing or differs from the checkout at query time (`Run::verdicts_at`). |

### How a run is isolated

- Inputs are read once into memory: `src/sim/grid_index.rs`, `verification/{check,extract}.sh`, `verification/GridBounds.lean`.
- They are staged in a fresh `proofview-verify-*` temp directory with `.aeneas` symlinked to the trusted toolchain. The directory is removed after the run.
- Only the staged `GridBounds.lean` gets appended `#print axioms` lines. The checkout is not modified.
- Staging and process start are serialized inside the process, which avoids `ETXTBSY` between concurrent runs.

### Opt-in result cache

`verify::check_blocking_cached(project, timeout)` and async `verify::check_cached(project, timeout)` behave like `check_blocking_with` / `check_with`, but reuse a stored whole-run result when nothing it depends on changed. The existing functions never read or write the cache. `Run::cache_outcome()` reports `Hit`, `Miss` or `Disabled(reason)` (an uncached run reports `Disabled("cache not requested")`).

- **Location:** `<project>/.proofview/cache/<key>.v1`, one file per key, written to a temp file in the same directory and renamed into place. The directories are created on demand with mode 0700 and are never followed through a symlink, neither to read nor to write (a symlinked `.proofview` disables the cache for that run). Add `.proofview/` to the project's ignore file.
- **Key:** SHA-256 over a versioned, length-prefixed encoding of a trust-policy version, the toolchain fingerprint, and the path and bytes of the four inputs in order. The key is computed from exactly the bytes the check runs on.
- **Toolchain fingerprint:** the content of `.aeneas/bin/{aeneas,charon,charon-driver,rust-toolchain}` plus the sorted names of the top-level entries of `.aeneas`. If any of those files cannot be read the cache is `Disabled` for that run: nothing is read or written and the check runs.
- **What is stored:** only complete runs (no `diagnostics.error`, exit code 0): verdicts and diagnostics. Timeouts, process failures, signals, snapshot failures and `Stale` verdicts are never stored.
- **A hit** returns the stored verdicts and diagnostics without running `check.sh`; freshness is judged against the current inputs, so `verdicts_at` still turns `Stale` when an input changes later.
- **Damaged entries** (truncated, bad checksum, other version or key, unknown status, axioms outside the grammar, a verdict that contradicts the grading rule, e.g. `Proved` with `sorryAx`, or stored theorem names that differ from the spec's theorems in order) are a miss and are overwritten. A cache that cannot be read or written never fails the run.
- **Not covered (trust assumption):** the Lean libraries and mathlib under `.aeneas` are not hashed, so changing them without changing the files above or the top-level names is not detected. The fingerprint is taken before the check starts; the toolchain is shared and not snapshotted. The checksum detects damage, not forgery: whoever can write `.proofview/cache` is trusted like the checkout.
- **Clear the cache** by deleting `.proofview/cache`.

### Limits

- Checks the declared contract against the pinned toolchain. It does not check that the contract is sufficient or that the T1 link is semantically correct.
- Uncached runs do not detect changes to the toolchain in `.aeneas`; re-run after them. Cached runs detect changes to the files listed above only.
- Lake and other tools may write caches into the trusted `.aeneas` directory (`XDG_CACHE_HOME`, `CARGO_HOME`, `.lake`).
- No timeout is applied by default; `check_with` and `check_blocking_with` take one that kills the check and every process it started, and reports it in `diagnostics.error`. Dropping the `check` future does not stop a running check. A snapshot failure returns no verdicts and sets `diagnostics.error`.
- Unix only (the staging uses a symlink).

### Checklist for reviewers

- [ ] `Proved` appears only with the admitted axioms.
- [ ] Editing any of the four inputs turns the verdict into `Stale`.
- [ ] The fixture test passes with `PROOFVIEW_FIXTURE_ROOT` set.
