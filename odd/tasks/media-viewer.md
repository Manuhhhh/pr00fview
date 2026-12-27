# Media viewer (task 113)

Built-in extension `media` on branch `feat/media-viewer`. Delivery: one local branch, no push. Tests: `./flint test --locked` through the command queue.

## Specs

User request: 'Quiero una extension built in que se pueda activar y dessactivar para visualizar imagenes, videos svg (el svg debe ser texto y donde van los checks ver la imagen) y quiero poder poner todos en pantalla completa'. Asked whether video needs sound: 'Sí'.

- S1: a built-in extension, enabled and disabled from Extensions like the others (`skills/pr00fview-extension/SKILL.md`, built-in kind). Disabled means the previous behavior, unchanged.
- S2: images (png, jpg, jpeg, gif, webp, bmp; animated gif animates) and videos (mp4, webm, mkv, mov, avi) are shown inside the app.
- S3: video has sound, play/pause and a seek bar; picture and sound stay in sync. Decided: ffmpeg/ffprobe for frames and ffplay for audio as child processes, no new library; kill them on pause, close, file change, disable and app exit; say clearly when a program is missing; restrict ffmpeg/ffplay input protocols to local files; never block the GPUI thread and bound frame memory.
- S4: a `.svg` opens as editable text as today, and the rendered image shows where the checks panel goes, updating as the text changes and saying so when the SVG is invalid.
- S5: images, video and the SVG preview can all go full screen, and Esc leaves it.

UI text uses `tr(es, en)`; the README is updated.

## Tasks

- T1 (S1) inline: manifest, icon and wiring of the built-in extension. done, 3b5de8f
- T2 (S2, S3) inline: domain rules and the ffmpeg/image adapter. done, e1c87bf
- T3 (S2, S3) inline: viewer in the code pane with player controls. done, 3b5de8f
- T4 (S4) inline: SVG preview in place of the checks. done, 3b5de8f
- T5 (S5) inline: full screen and Esc; README. done, 3b5de8f

## Log

- L1: 'Quiero una extension built in que se pueda activar y dessactivar para visualizar imagenes, videos svg (el svg debe ser texto y donde van los checks ver la imagen) y quiero poder poner todos en pantalla completa'
- L2: asked whether video needs sound: 'Sí'
- Evidence (2026-12-27), through the command queue with Flint: core `media` 3 passed; adapters `media`, `native`, `icons` passed; app suite 651 passed plus its integration tests; `make lint` clean. RED observed for Space reaching the player and for the status redraw of ffplay; the other tests were written beside their code and not seen failing.
- The status line of the real `ffplay` (n9.1) was checked with `SDL_AUDIODRIVER=dummy`; the sync tests use a stand-in script.
- Not verified: anything on screen, real audio sync by ear, full screen under a compositor, Windows.
- Open: the SVG renderer of GPUI loads local files that an SVG references.
- Next: the user tries it in the built app.
