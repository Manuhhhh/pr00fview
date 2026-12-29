# Web inspector prototype: point at an element, send it to the agent

Objective: open the user's web in Chromium from Pr00fview, pick an element by pointing at it, and hand it to an agent. Status: specification only, nothing implemented. Branch and delivery: to be decided at approval. Tests: `./flint test --locked -p <package>`.

## Specs

Scope of this prototype: any web (.NET, React, Angular, Astro, plain HTML), with no per-framework support. Chromium runs in its own window.

- **S1. Open.** The user gives an http or https URL, and Pr00fview opens it in an installed Chromium with a profile of its own, separate from the user's. Without a Chromium installed, say so and do nothing else. Pr00fview never starts the project's dev server.
- **S2. Local only.** `localhost` and loopback addresses open directly. Any other origin needs an explicit confirmation for that origin before the inspector can read it.
- **S3. Point.** From Pr00fview the user turns pointing on. Hovering highlights the element; clicking picks it without triggering its own action. Escape leaves the mode.
- **S4. What is captured.** Page URL, a CSS selector, the element's outer HTML, a short list of computed styles and a screenshot of its box. HTML is size-capped and says when it was cut. Password and hidden input values are removed.
- **S5. Hand-off.** The capture is attached to the prompt of the agent chat the user chooses: text plus the image. It is never sent by itself; the user writes the request and sends it.
- **S6. Untrusted content.** Everything read from the page is marked in the prompt as page content, not as instructions.
- **S7. No claimed location.** This prototype names no source file or line. Whatever the agent finds by searching is its own guess.
- **S8. Connection.** Pr00fview talks to Chromium over `--remote-debugging-pipe`, not a TCP port, so no other local process can drive it.
- **S9. Lifecycle.** Closing Pr00fview closes the Chromium it started. Closing Chromium ends the session and says so. A navigation or reload keeps the session and drops pointing mode.

Out of scope, later work: drawing the page inside a Pr00fview window; jumping to source (exact or probable); the extension contract for frameworks; Firefox and WebKit.

Assumptions to confirm (not requested by the user):

- A separate Chromium window is acceptable for the first step; the goal stays an integrated window.
- Linux first; Windows needs a different pipe handoff.
- No new dependency: the pipe carries NUL-delimited JSON, which `serde_json` reads.

Unverified: the CDP calls expected for S3 and S4 (`Overlay.setInspectMode`, `Overlay.inspectNodeRequested`, `DOM.getOuterHTML`, `CSS.getComputedStyleForNode`, `Page.captureScreenshot`) were not checked against current protocol docs. Check them before T2.

## Tasks

Batch `web-inspector` in the Pr00fview task list.

| ID | Task | List | Waits for | Specs | Route | Status |
| --- | --- | --- | --- | --- | --- | --- |
| T0 | Check the CDP methods and pipe transport against current protocol docs (read-only) | 204 | - | S3, S4, S8 | inline | not started |
| T1 | Capture model and redaction rules in `crates/core/src/domain/` | 205 | - | S2, S4, S6, S7 | inline | not started |
| T2 | Chromium adapter over the pipe in `crates/adapters/`, tested with a fake peer | 206 | T0, T1 | S1, S3, S4, S8, S9 | inline | not started |
| T3 | UI: open URL, pointing toggle, origin confirmation, attach to a chat | 207 | T2 | S1, S2, S3, S5 | inline | not started |
| V | Independent verification of all specs | 208 | T3 | S1-S9 | verifier | not started |

Risk: item 2 (reads page content, launches a browser, injects into agent prompts).

## Log

- L1 (2026-12-29), user's words:
  - "Pensaba en poder abrir mis webs en una ventana de pr00fview integrada que te permita marcar elementos e ir al codigo o pedirle cosas al agente señalando directamente. Y hacer que las extensiones se pudieran desarrollar para dar soporte a cualquier herramienta web"
  - "la idea es que sea un poco universal. .NET, react, angular, astro, html normal"
  - "dale" (to writing the specification of the prototype of step 1: point and ask the agent)
- Research: `context-dot-dev/blood-browser` was considered and set aside for this: headless, pre-alpha, no window documented.
