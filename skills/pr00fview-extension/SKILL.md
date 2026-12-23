---
name: pr00fview-extension
description: "Trigger: create extension, nueva extensión, provider, linter, LSP, grammar, palette, icons. Build Pr00fview extensions."
license: Apache-2.0
metadata:
  author: "Manuhhhh"
  version: "1.0"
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

1. What should the extension do? List tests or properties, lint, serve a language (LSP), run, check, test or lint commands, color syntax, give files icons, or add a color palette.
2. Which files is it for? Suffixes or whole names, such as `.py` or `Makefile`.
3. Which tool does it rely on, if any, and is it installed? Programs only.
4. Install it for yourself, or ship it built into Pr00fview?
5. What id and display name? Offer one from the answers.
6. For colors or icons: which colors or art, and is any of it third party? Ask for its license.

Then summarize the kind, files and behavior and get a yes.

## Decision Gates

| Need | Kind | Files | Installs to |
|------|------|-------|-------------|
| List tests or properties | Provider | manifest + executable | `providers/<id>/` |
| Lint or language server | Provider | manifest + executable | `providers/<id>/` |
| Commands in the footer | Data | `actions.json` | `extensions/<folder>/` |
| Colors, icons, palettes | Data | `*.sublime-syntax`, `*.tmTheme`, `icons.json`, `palettes.json` | `extensions/<folder>/` |
| Ships with the app | Built-in | `extensions/native/<id>/` + Rust wiring | compiled in |

## Execution Steps

Without a checkout, the files named here are at `https://github.com/Manuhhhh/pr00fview`.

1. Read the matching README section: "Installed providers", "Linters", "Language servers" or "Extensions". It defines protocol, formats and limits.
2. Installable provider: copy `extensions/node-test/`.
   - Manifest `pr00fview-extension.json`: `manifest: 1`, `protocol: 1`, `id` (`a-z0-9-`, not in `RESERVED`), `name`, `category` (`tests`, `properties`, `linter`, `lsp`), `detect.file_suffixes`, `command`; `lsp` also needs `language`.
   - `command[0]` is an executable file of the folder.
   - Flat folder: regular files only, max 64 files, 2 MiB each. The install folder name equals `id`.
3. Data extension: put the files at the folder top level. `extensions/lean4` is the grammar example.
   - `actions.json`: see README "Commands"; `extensions/native/rust-tests/actions.json` is the example. Show the user every command line before installing.
4. Built-in: create the manifest (no `command`) and `icons.json`, then wire:
   - `actions.json`, if it offers commands, and `built_in()` in `crates/adapters/src/actions.rs`
   - `natives()` and `RESERVED` in `crates/adapters/src/external.rs`
   - `built_in()` in `crates/adapters/src/icons.rs`, listing every icon file
   - description, and `STACKS` for a language part, in `crates/app/src/ui/extensions.rs`
   - expected list in `crates/adapters/tests/native.rs`
   - attribution in `extensions/native/NOTICE.md` for third-party art
5. Try an installable one with disposable config: `env -u PR00FVIEW_EXTENSIONS XDG_CONFIG_HOME="$(mktemp -d)" ./flint run -p pr00fview -- --install <folder>`. Installing runs nothing.
6. Built-in: run `./flint test --locked -p verify-core --test native`. It changes a public contract or compiled code, so follow the risk table in `AGENTS.md`.
7. Update the README when behavior, ids or formats change.

## Output Contract

Return the extension kind, files changed, checks run and checks skipped.

## References

- `../../README.md`
- `../../AGENTS.md`
- `../../extensions/node-test/provider.mjs`
