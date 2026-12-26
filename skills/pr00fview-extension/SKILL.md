---
name: pr00fview-extension
description: "Trigger: create extension, nueva extensión, provider, linter, LSP, panel, side bar, grammar, palette, icons, publish or release an extension. Build Pr00fview extensions."
license: Apache-2.0
metadata:
  author: "Manuhhhh"
  version: "1.5"
---

## Activation Contract

Use when adding or changing a Pr00fview extension, installable or built in.

## Hard Rules

- Pick the kind first; do not mix installable and built-in mechanics.
- Never report a declaration or diagnostic as proof or verification evidence.
- Never execute an unfamiliar extension. A provider runs with user permissions; there is no sandbox.
- Keep code, ids and UI copy in English; app UI strings use `tr(es, en)`.

## Ask First

Ask these one at a time, wait for each answer and skip those already answered. Write nothing until they are settled.

1. What should the extension do? List tests or properties, lint, serve a language (LSP), run, check, test or lint commands, add a panel of its own to the side bar, display files in a viewer, color syntax, give files icons, or add a color palette.
2. Which files is it for? Suffixes or whole names, such as `.py` or `Makefile`. Skip it for a panel.
3. Which tool does it rely on, if any, and is it installed? Programs only.
4. Install it for yourself, share it on GitHub, or ship it built into Pr00fview?
5. What id and display name? Offer one from the answers.
6. For colors or icons: which colors or art, and is any of it third party? Ask for its license.
7. For a panel: what is listed at the side, what opens over the code, and which actions change something outside the panel? Those need a `confirm`.
8. To share it: which repository, new or existing? Creating it, pushing and publishing a release each need a yes.

Then summarize the kind, files and behavior and get a yes.

## Decision Gates

| Need | Kind | Files | Installs to |
|------|------|-------|-------------|
| List tests or properties | Provider | manifest + executable | `providers/<id>/` |
| Lint or language server | Provider | manifest + executable | `providers/<id>/` |
| A file viewer | Provider | manifest with suffixes + executable | `providers/<id>/` |
| A panel in the side bar | Provider | manifest with `icon` + executable | `providers/<id>/` |
| Commands in the footer | Data | `actions.json` | `extensions/<folder>/` |
| Colors, icons, palettes | Data | `*.sublime-syntax`, `*.tmTheme`, `icons.json`, `palettes.json` | `extensions/<folder>/` |
| Ships with the app | Built-in | `extensions/native/<id>/` + Rust wiring | compiled in |

Running and testing are separate pieces:

| Wanted | Needs |
|--------|-------|
| A run, check, test or lint button | `actions.json`. It types the line into a terminal; a `test` command marks no result on any test. |
| Tests listed in the panel | A provider: installable, or built in as Rust. |
| ✓ or × on each listed test | Installable: `"runs": true` in the manifest and an answer to `"method": "run"`, as in `extensions/node-test`. Built in: a runner in `crates/adapters/src/execution/`, allowed in `execution_allowed` (`crates/app/src/ui/execution.rs`). |

## Execution Steps

Without a checkout, the files named here are at `https://github.com/Manuhhhh/pr00fview`.

1. Read the matching README section: "Installed providers", "Linters", "Language servers", "File viewers", "Panels" or "Extensions". It defines protocol, formats and limits.
2. Installable provider: copy `extensions/node-test/`, or `extensions/panel-example/` for a panel.
   - Manifest `pr00fview-extension.json`: `manifest: 1`, `protocol: 1`, `id` (`a-z0-9-`, not in `RESERVED`), `name`, `category` (`tests`, `properties`, `linter`, `lsp`, `panel`, `viewer`), `detect.file_suffixes`, `command`; `lsp` also needs `language`; `panel` needs `icon` and no suffixes.
   - Give it a logo: an `icons.json` with `{"logo": "logo.svg"}` and the file beside it, drawn for 32 pixels in the list and 64 in the install window. A label has room for two letters in a file icon; draw anything longer.
   - `command[0]` is an executable file of the folder. For Windows add a `.cmd` with the same name next to it: `@node "%~dp0provider.mjs" %*`.
   - A provider that runs tests gives one result per requested key and exits with 0 even when a test fails. Leave out a test whose result is unknown: never report it as passed. Say `"failed": true` when a hook or an unlisted test failed.
   - Paths in the messages use `/` on every system.
   - Viewer: read the workspace-relative path from `open`, send bounded BGRA frames and respond to drag, scroll and reset. Keep protocol output on stdout and diagnostics on stderr.
   - Panel: the program stays running and draws by sending blocks, one JSON message per line.
     - To add files to the right-click menu of the explorer, declare `creates` in the manifest and answer the action `create`, giving back its `revision`, which is of no view: do not drop it as an old event. Never replace a file that exists.
     - stdout is only protocol: write logs to stderr and flush each line. One invalid message stops it.
     - Raise `revision` when what an event refers to changes, and ignore events with another one.
     - Values come in `fields`. A field keeps what the user writes until its `value` changes; to empty it, change its `id`.
     - Keep answering while slow work runs: render its state with a way to cancel it.
     - Show what is nested as one `list` with `depth`, `open` and `icon`, not as several lists. Put what acts on an item in its `actions`, what is always at hand in the `actions` of the view, and add an `input` with `filters` when the list can be long.
     - With nothing to show yet, say so in a `center` with the button to start. Put long forms in the main place.
     - Give the room to what the panel is about. Main actions go first, in a `row` with `layout: "fill"` and one `primary`; secondary ones in `layout: "quiet"`; settings in `layout: "fields"`, not as a stack of selects.
     - Put each thing where people of that language expect it: what can be done with an item in its `menu`, output and errors in `bottom` with items that `open` their line, and menus and what starts the project in `header` (with `"header": true` in the manifest, which starts the program with the project). Send only what `features` of `open` names, and have another place for the rest.
     - Send a place again only when it changed: after an action, a new `main` comes over the code.
     - Ask for secrets with `secret: true` and never store or print them. Put errors above the fields.
     - Show `en` or `es` as `language` says.
   - Flat folder: regular files only, max 64 files, 2 MiB each. The install folder name equals `id`.
3. Data extension: put the files at the folder top level. `extensions/lean4` is the grammar example.
   - Give it a logo too, as in step 2. The list and the install window name it by its folder.
   - `actions.json`: see README "Commands"; `extensions/native/rust-tests/actions.json` is the example. Show the user every command line before installing.
   - Leave `in_package` out: nothing detects packages for an extension that only has data, so the command would never be offered, with no warning.
4. Built-in: create the manifest (no `command`) and `icons.json`, then wire:
   - `actions.json`, if it offers commands, and `built_in()` in `crates/adapters/src/actions.rs`
   - for `in_package` commands, the packages: from the extension's own provider or, without one, added in `load_panel` (`crates/app/src/ui/panel.rs`) as Flint's are
   - for commands another built-in also offers, dropping the repeated line in `offers` (`crates/app/src/ui/actions.rs`) as Flint's are
   - `natives()` and `RESERVED` in `crates/adapters/src/external.rs`
   - `built_in()` in `crates/adapters/src/icons.rs`, listing every icon file
   - description, and `STACKS` for a language part, in `crates/app/src/ui/extensions.rs`
   - for a panel, `category: "panel"` and `icon` in the manifest, a `PanelProgram` (`crates/core/src/ports/surface.rs`) in `crates/adapters`, and its id in the `panel` closure of `crates/app/src/main.rs`; `crates/adapters/src/sql/` is the example. Do its work on its own thread
   - expected list in `crates/adapters/tests/native.rs`
   - attribution in `extensions/native/NOTICE.md` for third-party art
5. Try an installable one with disposable config: `env -u PR00FVIEW_EXTENSIONS XDG_CONFIG_HOME="$(mktemp -d)" ./flint run -p pr00fview -- --install <folder>`. Installing runs nothing. For a panel, switch it on, press its button, allow it and use every action once.
6. Share it, if asked: one GitHub repository with a folder per extension, up to 32, or a single one at its top level. See README "Installing from GitHub".
   - **+ → Install from GitHub…** shows it before installing: the `# Title` and first paragraph of the README beside the extensions (up to 400 characters each), the first logo found, the release, and what each extension brings. Write that paragraph as its description; badges and images are skipped.
   - One extension that would be refused, such as an invalid manifest, keeps all of them from being installed.
   - Publish a GitHub release tagged `vX.Y.Z` for each version, raising it every time: `gh release create vX.Y.Z --generate-notes`. A tag alone is not a release. The link installs the latest release, not later commits, and who installed from it is offered the next one.
   - The manifest has no version: the release is the version. An update replaces every extension installed from that repository. What the user allowed in a project stays allowed.
   - Once published, paste the link in that window and check what it shows; `--install <link>` with the disposable config of step 5 installs it.
7. Built-in: run `./flint test --locked -p verify-core --test native`. It changes a public contract or compiled code, so follow the risk table in `AGENTS.md`.
8. Check that it stands alone: with every other extension off, open one of its files and confirm that all it offers appears. For a built-in with commands, pin it with a test like `flint_alone_offers_its_commands_even_when_cargo_is_the_compiler`.
9. Update the README when behavior, ids or formats change.

## Output Contract

Return the extension kind, files changed, checks run and checks skipped. When shared, also the repository link and the release tag.

## References

- `../../README.md`
- `../../AGENTS.md`
- `../../extensions/node-test/provider.mjs`
- `../../extensions/panel-example/panel.mjs`
