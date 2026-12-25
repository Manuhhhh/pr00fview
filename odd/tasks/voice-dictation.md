# Voice dictation with Cloudflare Workers AI

Objective: speak a request and have its text in the terminal of an agent, with almost no memory or CPU used by Pr00fview. Status: plan only, nothing implemented or authorized. Proposed branch: `feature/voice-dictation` from `develop`.
Delivery: ask-on-risk. Runner: focused `./flint test --locked -p <crate> <filter>` while iterating, `make ci` before publishing.

## Specs

Requested: "no me gusta, quiero que pr00fview consuma poco, no hay servicios en nube con capas gratuitas" and "documenta con cloudflare workers en odd". Everything else below is a proposed assumption until the user accepts it.

- S1 Light: no speech model is installed, downloaded or run on the machine. With dictation off or idle there is no process, open microphone or connection.
- S2 Cloud: the recording is transcribed by Cloudflare Workers AI with `@cf/openai/whisper-large-v3-turbo`.
- S3 Choice: off by default. Before it is turned on, the setting says that the audio is sent to Cloudflare.
- S4 Own account: each user gives their own account ID and API token. Pr00fview ships none. The token is kept in the system keyring, never in preferences, logs, messages or the arguments of a process. Without a keyring it is not stored, and the setting says so.
- S5 Recording: one shortcut starts and stops it, and Escape discards it. While the microphone is open it is always visible. It stops by itself at 60 seconds.
- S6 Result: the text is pasted into the terminal that was active when the recording started, as one line without control characters. Enter is never pressed: the user reads it and sends it. If that terminal is gone, the text is offered to copy.
- S7 Language: that of the interface by default, with a choice of Spanish, English or automatic.
- S8 Failure: no microphone, no recorder, no network, a rejected token and the daily limit each have their own message. Nothing is pasted, and terminals are never blocked. There are no automatic retries.
- S9 Private: the audio is deleted after the answer, a failure or a discard. Neither audio nor text is logged.

Out of scope: a local model, live transcription while speaking, voice commands, other providers, dictation in the editor or other fields, a Worker of our own.

## Tasks

- T0 S2: with the user's account and permission, send one short recording in Spanish and record here the accepted format, the response, the time it takes and the neurons used. Inline. Pending. Risk: item 2 (uses a real token).
- T1 S5 S6 S7 S8: domain: states of a dictation, limit of time, cleaning of the text and kinds of failure. Inline. Pending. Risk: none.
- T2 S1 S5 S9: port and Linux adapter that records. Inline. Pending. Risk: item 2 (runs a program and opens the microphone).
- T3 S2 S4 S8 S9: port and adapter for Workers AI, tested against a fake program. Depends on T0. Inline. Pending. Risk: item 2 (sends a credential and audio).
- T4 S4: the token in the keyring, beside the SQL passwords and without changing how those are found. Inline. Pending. Risk: item 2 (credentials).
- T5 S3 S4 S7: the settings: switch, notice, account, token and language. Depends on T4. Inline. Pending. Risk: none.
- T6 S5 S6 S8: the shortcut, the recording mark and the paste. Depends on T1 to T5. Inline. Pending. Risk: item 4 (the terminal can change or close meanwhile).
- T7 S1 S5: recording on Windows, tested in the VM. Inline. Pending. Risk: item 5.
- T8: README and both languages. Inline. Pending. Risk: none.

T0 to T6 are the first usable version, on Linux.

## Acceptance

- With dictation off, the shortcut records nothing and opens no connection.
- A dictated text appears in the terminal where it started, even after changing to another one, and is not sent.
- A transcription with line breaks or control characters cannot run a command.
- The token does not appear in the preferences, the messages or the arguments of any process.
- After success, failure and discard, no audio is left on disk.
- Each failure of S8 shows its message, and the terminal keeps working.
- No automated test uses the microphone, the real keyring or the network.

## The service

Read in the documentation on 2026-12-25; nothing has been called yet.

| Point | What is documented |
| --- | --- |
| Request | `POST https://api.cloudflare.com/client/v4/accounts/{ACCOUNT_ID}/ai/run/@cf/openai/whisper-large-v3-turbo` with `Authorization: Bearer {API_TOKEN}`. The guide shows this form with another model. |
| Body | JSON. `audio` in base64 is required; `language`, `vad_filter` and `initial_prompt` are optional. |
| Response | `text`, besides `segments`, `word_count`, `vtt` and `transcription_info`. |
| Token | Permissions "Workers AI - Read" and "Workers AI - Edit". |
| Free use | 10,000 neurons a day for the whole account, renewed at 00:00 UTC. At 46.63 neurons a minute that is about 214 minutes. |
| Past it | On the free plan requests fail. On a paid plan they are charged at $0.011 per 1,000 neurons. |
| Rate | 720 requests a minute for speech recognition. |
| Data | The model page says "Zero data retention: Yes", and Cloudflare does not train with the content. |
| Not documented | Accepted audio formats and the largest request. T0 checks the format; S5 keeps requests small. |

Sources: [model](https://developers.cloudflare.com/workers-ai/models/whisper-large-v3-turbo/), [its input](https://developers.cloudflare.com/workers-ai/models/whisper-large-v3-turbo/schema-input.json), [REST API](https://developers.cloudflare.com/workers-ai/get-started/rest-api/), [prices](https://developers.cloudflare.com/workers-ai/platform/pricing/), [limits](https://developers.cloudflare.com/workers-ai/platform/limits/), [data](https://developers.cloudflare.com/workers-ai/platform/data-usage/).

## Design notes

- Built in, not an extension: the categories of `crates/adapters/src/external.rs` are tests, properties, linter, lsp and panel, and none is meant for dictating into a terminal.
- No Worker is deployed: the REST API is enough, and a shared Worker would spend one account's allowance for everyone.
- Recording on Linux: `pw-record` or `parecord`, the counterparts of the players in `crates/adapters/src/sound.rs`. No new dependency. At 16 kHz, mono and 16 bits, 60 seconds are about 1.9 MB, or 2.6 MB in base64.
- HTTPS: `curl`, as `crates/adapters/src/update.rs` does. The token goes through standard input, not the arguments, which other processes can read.
- Keyring: `crates/adapters/src/sql/vault/` already speaks to the Secret Service and to the Windows Credential Manager, but its `Login` is only for databases. T4 shares the access without changing the stored attributes, or saved passwords would be lost.
- Paste: use the existing paste of the terminal (`Service::paste`), which respects bracketed paste. S6 cleans the text first, because a program without that mode would take a line break as Enter.
- `pr00fview-core` stays without dependencies.

## Open points

- The shortcut. Recommended: a configurable one in the keymap, chosen in T6 after checking that it does not take a key from the terminal.

## Log

- L1: 2026-12-25, original requests, verbatim: "mediante el skd de claude code se puede usar la funcion dictate?", "cuanto consume whisper cpp", "no me gusta, quiero que pr00fview consuma poco, no hay servicios en nube con capas gratuitas" and "documenta con cloudflare workers en odd".
- L2: 2026-12-25, discarded: the dictation of Claude Code, which its documentation describes only for the interactive CLI and VS Code; and `whisper.cpp`, whose `small` model takes about 852 MB of memory.
- L3: 2026-12-25, preferred over Azure (5 hours a month), Google (60 minutes a month) and Deepgram (a single credit of $200) for its daily allowance. The limits of the free plan of Groq could not be confirmed.
