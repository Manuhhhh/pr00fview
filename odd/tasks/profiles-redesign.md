# Profiles redesign

Objective: manage agent profiles in the app and choose one per session. Branches: `feat/profile-editing` (T1), `feat/session-profiles` (T2), `feat/profiles-menu` (T3), from develop. Delivery: `ask-on-risk`. Tests: `pr00fview --agents command run test --wait -- --locked -p <package>`; no `make ci`.

## Specs

- S1. "rediseñar el sistema de perfiles, poder editar perfiles y editar en un menu como este (evidentemente panteniendo la estetica y diseño de pr00fview, pero el menu con esass funciones". Reference: `/home/mnh/.cache/pr00fview/attachments/pasted-1798400861532872894-0.png`. In scope from it (L3): header "Profiles / On this computer" with New profile, refresh and close; list on the left with search "Name, model or effort", provider filter chips with counts, "In use" and "All profiles"; on the right the name, the default badge, "Use in this session", an overflow menu (rename, duplicate, delete, set as default) and agent, model and effort of the orchestrator and of the workers.
- S2. Out of scope (L3): "Who writes code", "Controlled Engineering", "Import".
- S3. "que en el footer vos puedas seleccionar entre tus perfiles seleccionas o ir a manage profiles". The footer menu lists the profiles to select and opens Manage profiles.
- S4. "tambien quiero mover el boton de profiles a la izquierda del footer".
- S5 (L4, "Por sesión"). There is a default profile for what is new, and each orchestrator session remembers its own, which its workers use. It survives a restart and chat restore.
- S6. Kept from before: "cuando uso algo que no es un perfil configurado, que los workers sean del mismo agente que los crea". A chosen profile that is missing or unreadable refuses the spawn, never silently another. `profiles.json` keeps loading as written today.

Assumptions (not asked, to confirm): the default is the stored selection of today; the footer selection applies to the session on screen, or sets the default with none; model and effort lists come from what each agent last announced, with free text when nothing is known; "no value" means what was chosen last.

## Tasks

- T1 (S1, S6): create, rename, duplicate, delete and save profiles without losing anything in the file. Delegated. Done, merged in 95d61fa.
- T2 (S5, S6): per-session profile in the terminal service and protocol; keep each agent's last announced model catalog for the UI. Delegated. Done, merged in 95d61fa.
- T3 (S1-S5): Manage profiles view, footer menu, button on the left, docs. Delegated, after T1 and T2. Done, merged in 95d61fa.

## Log

- L1 (2026-12-27): "Agrega como tarea (no la comiences) rediseñar el sistema de perfiles, poder editar perfiles y editar en un menu como este (evidentemente panteniendo la estetica y diseño de pr00fview, pero el menu con esass funciones, y que en el footer vos puedas seleccionar entre tus perfiles seleccionas o ir a manage profiles, tambien quiero mover el boton de profiles a la izquierda del footer".
- L2 (2026-12-27): "Vamos con el rediseño".
- L3 (2026-12-27): asked what to include; chose "Lo que ya existe": list with search and provider filters, create, rename, duplicate, delete, default, use in the session, and edit agent, model and effort of orchestrator and workers; profiles button on the left of the footer.
- L4 (2026-12-27): asked how default and session differ; chose "Por sesión".
- T1 reported (d631996, `feat/profile-editing`): `profiles::edit(&Change) -> Result<Stored, Failed>`, rules in `domain::profile::plan`. Worker checks passed, independent verification pending. Known limits: a rename does not update names sessions remember; edits are serialized within one process only.
- Verification of d631996 and 5002440: each passes; blocker for the combination (S6): a rename leaves sessions pinned to the old name, so their spawns are refused, or run another profile that later takes that name. T3 must move the names inside the service (every stored session, not only the ones a window shows); check it when T3 reports. Also for T3: show a session's profile only once `Update::SessionProfile` arrives. Non-blocking: a dangling `profiles.json` symlink is replaced by a file; unknown numbers beyond f64/u64 precision are rewritten.
- L5 (2026-12-27): "cuando este el rediseño reinstala asi lo veo". Installed a51e3e2 from `feat/profiles-menu` with `make install` (command 101 passed). Not merged; not checked on screen; verification of a51e3e2 pending.
- L6 (2026-12-27): "Me gusta pero hace falta un set default [Image#2], iconos y colores para diferenciar las cosas".
- L7 (2026-12-27): "lo mismo el selector de profiles, agregale un buscador arrible al selector del footter".
- 234594b: Set as default in the title, agent icons and colors, search in the footer list; fixes for the two blockers found on a51e3e2 (stale default in another window; a rename failing midway). Lint and tests of the three packages passed; installed with command 101. Recheck by the verifier pending.
- Recheck of 234594b: B1 and B2 fixed; new blocker, keys written in the footer search ran review shortcuts. Fixed in a16edcf (RED then GREEN; pr00fview tests and lint passed), installed; not rechecked by the verifier. Pending: on-screen approval, then merge.
- L8 (2026-12-27): "[Image#1] el contenido alineado a la izquierda, no a lla derecha". Fixed in ca95292.
- L9 (2026-12-27): "[Image#1] saca mixed de las opciones que se generan". 512cb75: the generated `profiles.json` has Claude and Codex only; footer menu widened to 310. Installed.
- Routing: T1 and T2 are independent units with disjoint files, launched together; T3 starts by merging both branches into its own. High risk: T2 (items 3 and 4), T1 (item 1: rewrites a file the user writes).
- L10 (2026-12-28): the user confirmed they tried the redesign ("Si lo probe") after being asked to verify and merge. Recheck found Space leaving the profile search; fixed in b951221, together with a chord regression of that fix (RED then GREEN; 689 pr00fview tests and lint passed). Space fix rechecked by the verifier: PASS; the later chord change is covered by its test only. Merged into develop (95d61fa), not pushed; the installed binary predates b951221.
