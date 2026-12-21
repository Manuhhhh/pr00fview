# Always-on editor with gutter, colors and Save/Discard
Replace the read-only source pane + `e` edit mode with one always-live editor.
Files: crates/app/src/ui/{editor.rs,mod.rs,panes.rs,editor_regressions.rs}, crates/app/src/main.rs.

## Specs
- S1: "Quiero que el modo edicion este siempre disponible, que no tengas que presionar E" — the editor is the source pane whenever a file is open; the `e` key and Escape-to-leave are gone.
- S2: "cuando entro en modo edicion se pierde el espaciado del texto, los numeros de linea y el coloreado, eso no deberia pasar" — the editor shows line numbers, keeps the code's spacing/monospace layout and syntax colors (also while typing: recolored shortly after edits). Contract markers/active function row of the old read-only pane stay (only when contracts exist); clicking a function's line still selects its contract.
- S3: "quiero que cuando hago cambios aparezcan dos botones arriba que digan guardar y descartar" — only while the draft is modified, the toolbar shows `Guardar` and `Descartar`.
- S4: "que descartar pida confirmacion en un modal" — `Descartar` opens a modal (Cancelar / Descartar); only the confirm reverts the draft to the saved text. Leaving a modified file or workspace also asks through the same modal instead of silently dropping the draft.

## Tasks
- [x] T1 (S1-S4): implement in the four UI files + main.rs; update/replace tests. Route: one writer. Commit: 4524024 (merged in 1687c52, with the workspace navigation work).
- [x] T2 (L2-L4): Guardar/Descartar in the source heading; Ctrl+Left/Right, Ctrl+Backspace/Delete, Alt+Up/Down in the buffer + editor bindings. Done inline; buffer tests in crates/core/tests/buffer.rs. Commit: 4524024 (editor.rs, buffer.rs); later perf follow-ups b9c8efd and 768866c.

## Log
L1: "Quiero que el modo edicion este siempre disponible, que no tengas que presionar E, otra cosa que noto es que cuando entro en modo edicion se pierde el espaciado del texto, los numeros de linea y el coloreado, eso no deberia pasar, quiero que cuando hago cambios aparezcan dos botones arriba que digan guardar y descartar. que descartar pida confirmacion en un modal"
L2: "los botones de guardar y descartar no los quiero en el header. Los quiero aqui donde te los marco en rojo" (the source pane heading, right side, where `N líneas · modificado` is) — moved there.
L3: "dale funcionalidad al ctrl backspace para borrar palabras y al ctrrl left y right para mover el cursor"
L4: "y al alt up down para mover la linea o lineas seleccionadas"
L5: Closed by the parent on 2026-12-21. Observed: `make test` (Flint) all suites pass (core 105, others 14/26/5/7/13/6 passed, 0 failed). Code present: Guardar/Descartar and the discard modal in `crates/app/src/ui/mod.rs`; word moves and Ctrl+Backspace/Delete tests in `crates/core/tests/buffer.rs`. Not re-observed in the window this session: gutter/colors while typing (S2) and the modal's visual flow (S3-S4); covered by `editor_regressions.rs` tests only. `bash ci/quality.sh` (Cargo gate) not run here.
