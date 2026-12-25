# Desktop notifications of agents

Objective: a system notification when an agent finishes, fails or waits for an answer in a terminal the user is not looking at. Status: plan only, nothing implemented or authorized. Order: 5 of 6; independent of the others. Proposed branch: `feature/agent-notifications` from `develop`.
Delivery: ask-on-risk. Runner: focused `./flint test --locked -p <crate> <filter>` while iterating, `make ci` before publishing.

## Specs

Requested: "Redacta en odd todo lo que agregarías." The proposal it refers to: "Más adelante sumaría avisos de escritorio". Everything else below is a proposed assumption until the user accepts it.

- S1 When: on the same changes of state that play a sound today (**Finished** and **Asks**), only as reported by the agent. Without a report there is no notification.
- S2 Choice: off by default. A setting beside the sounds, independent of them: notifications can be on with sounds off.
- S3 Not in view: never for the terminal on screen while the window is focused.
- S4 Content: the agent, the name of the terminal and what happened. Never the contents of the screen, the request or paths: notifications may show on a locked screen.
- S5 Press: pressing it brings the window forward and shows that terminal, where the system allows it. It never answers the agent.
- S6 Window closed: the terminal service sends them, as it does with the sounds. With a window open there is one notification, not two.
- S7 No noise: a new notification of the same terminal replaces the previous one.
- S8 Failure: a system without notifications does not block or delay the terminals. The setting says that they are not available.

Out of scope: notifications on a phone, an inbox, do-not-disturb hours (the system's apply).

## Tasks

- T1 S1 S3 S4 S7: decide what to announce, in `domain/agent.rs`, reusing `chime` so sounds and notifications cannot disagree. Inline. Pending. Risk: none.
- T2 S4 S7 S8: port and adapter for Linux. Inline. Pending. Risk: item 5 (may add a dependency).
- T3 S2 S3: the setting and the notification from the window, beside `ui/sounds.rs`. Inline. Pending. Risk: none.
- T4 S6: from the terminal service with no window open. Inline. Pending. Risk: item 4 (hand over between window and service).
- T5 S5: go to the terminal on a press. Inline. Pending. Risk: none.
- T6: Windows, tested in the VM. Inline. Pending. Risk: item 5.
- T7: README and both languages. Inline. Pending. Risk: none.

T1 to T3 are the first usable version.

## Acceptance

- An agent that finishes in a hidden terminal gives one notification; in the one on screen, none.
- With sounds off and notifications on, the notification appears and nothing plays.
- With no window open, there is exactly one.
- Without a notification service, the terminal keeps working and the setting says why.

## Design notes

- `notify-rust` is already in `Cargo.lock`, brought by another package. Find out which one, whether it can be used on both systems and whether it is current before adding it directly. `pr00fview-core` stays without dependencies.
- The service already hears the same changes with no window (`Service::watched`). Follow the way it decides who plays a sound.
- On Windows a notification needs a registered application; the version without an installer may not have one. T6 has to check both.

## Open points

- None that block T1.

## Log

- L1: 2026-12-24, original requests, verbatim: "Compara este IDE con el IDE Orca y decime que  poodríamos agregar" and, after the comparison, "Redacta en odd todo lo que agregarías."
- L2: 2026-12-24, reference: [Orca, notifications](https://orca.dev/docs/notifications), read but not tried. It joins a system notification, a sound and a mark when an agent goes from working to idle. Here sounds and the marks of the list already exist; only the notification is missing.
