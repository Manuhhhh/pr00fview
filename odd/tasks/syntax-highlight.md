# Syntax highlighting through installable extensions
Branch: feat/workspace-and-highlight. Rust and Lean only for now.

## Specs
- S1. "Quiero poder instalar extensiones que coloreen el texto. por ahora solo rust y lean"
- S2. Extension format (user chose "Gramática TextMate en carpeta"): a folder holding `*.sublime-syntax` grammars and optional `*.tmTheme` themes, loaded with the `syntect` crate (native Oniguruma regex backend, `default-onig`; building needs a C compiler. Originally `default-fancy`, see L5). JSON `.tmLanguage.json` is out of scope (the only loader is a 0.1.0 crate with 363 downloads; report this, do not add it).
- S3. Install location: `$PROOFVIEW_EXTENSIONS` if set, else `$XDG_CONFIG_HOME/proofview/extensions`, else `~/.config/proofview/extensions`. Every immediate subfolder is one extension. The installed set is loaded when the app starts.
- S4. `proofview --install <folder>` copies a folder into the extensions directory (refuse a folder with no `.sublime-syntax`/`.tmTheme`, refuse an existing destination, never follow symlinks, copy regular files only, cap each file at 2 MiB), prints where it went, exits 0; errors go to stderr with exit code 1.
- S5. Language is picked by file extension (`rs`, `lean`). Built-in Rust comes from syntect's default syntaxes; an installed extension for the same extension wins. Lean has no built-in grammar: without an extension Lean text stays uncolored.
- S6. Colors: the extension's `.tmTheme` (last one found, sorted by path) or else syntect's built-in dark theme `base16-eighties.dark`. Only foreground color, bold and italic are used; background is ignored. Key `c` toggles color on/off ("Colores del tema de la extensión, desactivables"); off is the existing monochrome look. The rest of the UI stays monochrome.
- S7. Both panes are colored: the Rust source lines and each Lean theorem statement.
- S8. Highlighting runs on the background executor with the load (never on the GPUI thread), and a missing grammar, a broken extension file or a theme error degrades to uncolored text and never to a failed review. A broken extension is reported once on stderr.
- S9. Architecture per AGENTS.md: spans are pure data in `crates/core/src/domain/highlight.rs` (`Span { start, end, color: Option<u32>, bold, italic }`, byte offsets inside one line without its terminator, `LineSpans = Vec<Span>`); a port `Highlighter` in `crates/core/src/ports/highlight.rs`; `load_review` takes `&dyn Highlighter` and fills `Review.source_spans: Vec<LineSpans>` and `Review.statement_spans[function][contract]: Vec<LineSpans>`; the syntect adapter lives in `crates/adapters/src/highlight.rs`; the UI only turns spans into GPUI `HighlightStyle`. `proofview-core` stays dependency-free.
- S10. Add `[profile.dev.package."*"] opt-level = 3` to the workspace `Cargo.toml` and document why in the README (dependencies optimized in dev builds).
- S11. Docs: README section "Extensions" (install, folder layout, `c` key, limits) and an example extension `extensions/lean4/` holding the Lean 4 grammar from sharkdp/bat (`assets/syntaxes/02_Extra/Lean.sublime-syntax`, MIT/Apache-2.0) with its license note; review the downloaded file before adding it.

## Tasks
- [x] T1 (S9): domain `Span`, port `Highlighter`, `load_review` + `Review` fields, core tests with a fake highlighter (RED first).
- [x] T2 (S2-S6, S8): syntect adapter, extension discovery, `--install`, adapter tests with a tiny fixture grammar and theme.
- [x] T3 (S4-S7, S10, S11): CLI `--install`, wiring in `main.rs`, UI spans → `StyledText` highlights, `c` toggle, README, example extension.

## Log
- L1. "Quiero poder instalar extensiones que coloreen el texto. por ahora solo rust y lean"
- L2. User chose: extension = "Gramática TextMate en carpeta (Recomendado)"; color = "Colores del tema de la extensión, desactivables".
- L3. Worker (gentle-ai-worker) implemented T1-T3. Verified by the parent: `bash ci/quality.sh` exit 0; `--install` exit 0, a second install exit 1; Rust colors seen in the window. Not seen: Lean colors in the contracts pane and the `c` toggle (only the footer label). Not added: JSON `.tmLanguage.json` grammars (S2). The worker reported `[profile.dev.package."*"]` as pre-existing; it was in fact added by this change (S10).
- L4. Follow-ups: measure per-frame cost of cloning highlight ranges; look at the Lean pane colors with a contract-bearing file (`grid_index.rs`).
- L5. L-onig: the user chose to switch `syntect` from `default-fancy` (pure Rust) to `default-onig` ("el regex nativo de rust no me gusta mucho"): full 3,210-line file 300 ms -> 81 ms. S2 rewritten accordingly: the "no C dependency" clause is gone; a C compiler is needed to build. Code already uses `default-onig` (`crates/adapters/Cargo.toml`).
