# File windows and terminal windows
Numbered window bars for open files and terminal tabs. Branch `feat/file-windows`, delivery `ask-on-risk`, tests `make test`, gate `make ci` (run with `CARGO_BUILD_JOBS=6 nice -n 19 ionice -c3`).

## Specs
- S1: "Quiero cambiar el binding de ctrl + num para cambiar de ventana de terminal a alt + num, el ctrl + num va a quedar para moverse de archivos". "con alt left y right tmb quiero desplazarme de terminal laterlamente, lo mismo con ctrl."
- S2: "SI sumado al movimiento mantengo shift lo que va a ocurrir es que en vez de cambiar de ventana, se van a intercambiar de posicion, ya sea con left right o numeros"
- S3: "escribiendo se comporta para moverse en el texto y seleccionar texto, si presionas escape y se deselecciona todo el texto, se comporta para moverte de ventana" (Ctrl+arrows and Ctrl+Shift+arrows).
- S4: "cuando abris archivos la idea es que se repartan el ancho equitativamente los contenedores y esten numerados para acceder a ellos". They take the place of the file header (name and line count).
- S5: "Elijo la B dos barras." Terminal windows replace the terminal header, and "tambien se verian cuando estas escribiendo en un archivo".
- S6: "El boton de show hide diff pasaria a ser un icono abajo a la derecha en el footer y los otros botones se descartarian."
- S7: "debe haber un width minimo para que no se hagan demasiado dificiles de clickear las ventanas, cuando ese width sea alcanzado, directamente se comportara como un scroll horizontal (sin scrollba)"
- Assumption: each file window keeps its unsaved draft (told to the user, not objected to).
- Assumption: a file window closes with its × or Ctrl+W, asking first when it has unsaved changes.

## Tasks
- T1 (S1) Ctrl+T / Ctrl+Shift+T, modal keys, dev profile. inline. done.
- T2 (S1, S2) Terminal tabs: Alt+num, Alt+arrows, Shift swaps. inline. done; tests `cargo test --workspace --no-fail-fast` 947 passed.
- T3 (S4) Keep one draft per open file; switching never discards. inline. done; tests `cargo test --workspace --no-fail-fast` 947 passed.
- T4 (S1-S4, S7) File window bar and Ctrl shortcuts. inline. done; tests `cargo test --workspace --no-fail-fast` 947 passed.
- T5 (S5, S6, S7) Terminal bar in both views, header removed, diff icon in the footer. inline. done; tests `cargo test --workspace --no-fail-fast` 947 passed.

## Log
- 2026-12-22: review found a stale discard flag losing a draft and Ctrl arrows taken from a focused terminal; both fixed with tests.
- 2026-12-22: intermittent failures in `verify-core` terminal tests (untouched by this branch) under `make ci`; they pass on rerun. Editor-focus rule (S3) and the layout have no automated test.
- L1 (2026-12-22): "Quiero cambiar el binding de ctrl + num para cambiar de ventana de terminal a alt + num, el ctrl + num va a quedar para moverse de archivos, quiero implementar un sistema de ventanas de archivos [...]" (quoted in S1, S4-S7).
- Risk: item 6 and 3 (keyboard contract; unsaved drafts must not be lost).
