//! What the window and the terminal service say to each other: frames of
//! `[length u32 LE][JSON]`. The greeting must stay readable across versions.

pub(super) mod commands;
mod session;
pub(super) use commands::{decode_entries, encode_entries};

use super::agents::{read_refusal, refusal_code};
use pr00fview_core::{
    domain::{
        agent::{Activity, Agent, Presence},
        keys::KeyPress,
        screen::{Color, Run, Screen, Style},
        terminal::TabState,
    },
    ports::terminal::{
        Command, Fault, MouseAction, MouseButton, SelectPoint, Selecting, Undelivered, Update,
    },
};
use serde_json::{Value, json};
use std::{
    io::{self, Read, Write},
    sync::Arc,
};

/// Bumped whenever the messages below change meaning.
pub const VERSION: u64 = 2;

const MAX_FRAME: usize = 16 * 1024 * 1024;

pub fn write_frame(out: &mut impl Write, message: &Value) -> io::Result<()> {
    let body = message.to_string().into_bytes();
    let length = u32::try_from(body.len())
        .ok()
        .filter(|_| body.len() <= MAX_FRAME)
        .ok_or_else(|| io::Error::other("Frame too large"))?;
    let mut frame = Vec::with_capacity(4 + body.len());
    frame.extend_from_slice(&length.to_le_bytes());
    frame.extend_from_slice(&body);
    out.write_all(&frame)
}

pub fn read_frame(input: &mut impl Read) -> io::Result<Value> {
    let mut head = [0; 4];
    input.read_exact(&mut head)?;
    let length = u32::from_le_bytes(head) as usize;
    if length > MAX_FRAME {
        return Err(io::Error::other("Frame longer than the protocol allows"));
    }
    let mut body = vec![0; length];
    input.read_exact(&mut body)?;
    serde_json::from_slice(&body).map_err(io::Error::other)
}

/// The window's greeting: its version and the list whose terminals it may see.
pub fn hello(list: &str) -> Value {
    json!({"hello": VERSION, "list": list, "confirm_worker": true, "command_kinds": true, "command_args": true,
           "session_profiles": true})
}

/// These profiles require a native provider. Never route their prompts to a legacy adapter.
pub(super) const NATIVE: &[Agent] = &[Agent::Codex, Agent::ClaudeCode, Agent::Pi];

pub fn welcome() -> Value {
    // Added later: a window asks a service from before for no integrated agent.
    let native: Vec<_> = NATIVE.iter().map(|agent| agent.command()).collect();
    json!({"welcome": VERSION, "acp": true, "acp_profiles": true, "native_agents": native,
           "agent_restart": true, "agent_resume": true, "agent_tuning": true, "profile_resume": true,
           "session_profiles": true,
           "agent_mode": true, "command_kinds": true, "command_args": true, "command_once": true, "command_forget": true, "ask_on_connect": true, "shutdown": true, "closed": true})
}

fn number<T: TryFrom<u64>>(value: &Value) -> Option<T> {
    T::try_from(value.as_u64()?).ok()
}

fn point(at: SelectPoint) -> Value {
    json!([at.column, at.row, at.right_half])
}

fn read_point(value: &Value) -> Option<SelectPoint> {
    Some(SelectPoint {
        column: number(&value[0])?,
        row: number(&value[1])?,
        right_half: value[2].as_bool()?,
    })
}

/// `None` for the commands the window handles by itself.
pub fn encode_command(command: &Command) -> Option<Value> {
    Some(match command {
        Command::Connect => json!({"do": "list"}),
        Command::SessionProfile { tab, profile } => {
            json!({"do": "session-profile", "tab": tab, "profile": profile})
        }
        Command::Launch { tab, cwd } => {
            json!({"do": "launch", "tab": tab, "cwd": cwd.to_str()?})
        }
        Command::Close { tab } => json!({"do": "close", "tab": tab}),
        Command::Show(tab) => json!({"do": "show", "tab": tab}),
        Command::Resize { columns, rows } => {
            json!({"do": "resize", "columns": columns, "rows": rows})
        }
        Command::Key(k) => json!({
            "do": "key", "key": k.key, "text": k.text, "control": k.control,
            "alt": k.alt, "shift": k.shift, "platform": k.platform,
        }),
        Command::Enter { tab } => json!({"do": "enter", "tab": tab}),
        Command::Relay { tab, text } => json!({"do": "relay", "tab": tab, "text": text}),
        Command::Paste(text) => json!({"do": "paste", "text": text}),
        Command::Scroll(lines) => json!({"do": "scroll", "lines": lines}),
        Command::Wheel { lines, at } => {
            json!({"do": "wheel", "lines": lines, "at": point(*at)})
        }
        Command::Select(Selecting::Start(at, clicks)) => {
            json!({"do": "select", "start": point(*at), "clicks": clicks})
        }
        Command::Select(Selecting::Extend(at)) => {
            json!({"do": "select", "extend": point(*at)})
        }
        Command::Mouse {
            button,
            action,
            at,
            alt,
            control,
        } => json!({
            "do": "mouse", "button": button_name(*button), "action": action_name(*action),
            "at": point(*at), "alt": alt, "control": control,
        }),
        Command::Copy => json!({"do": "copy"}),
        Command::Commands(action) => commands::encode_action(action)?,
        Command::Planning { tab, on } => json!({"do":"planning","tab":tab,"on":on}),
        Command::Processes(tabs) => json!({"do": "processes", "tabs": tabs}),
        Command::Agent(action) => session::encode_action(action)?,
        Command::Notes { id, tab, text } => {
            json!({"do": "notes", "id": id, "tab": tab, "text": text})
        }
        Command::Save(_) => return None,
        Command::Shutdown => json!({"do": "shutdown"}),
    })
}

fn button_name(button: MouseButton) -> &'static str {
    match button {
        MouseButton::Left => "left",
        MouseButton::Middle => "middle",
        MouseButton::Right => "right",
    }
}

fn action_name(action: MouseAction) -> &'static str {
    match action {
        MouseAction::Press => "press",
        MouseAction::Drag => "drag",
        MouseAction::Release => "release",
        MouseAction::Move => "move",
    }
}

pub fn decode_command(value: &Value) -> Option<Command> {
    let tab = || number(&value["tab"]);
    Some(match value["do"].as_str()? {
        "session-profile" => Command::SessionProfile {
            tab: number(&value["tab"])?,
            profile: value["profile"].as_str()?.to_owned(),
        },
        "list" => Command::Connect,
        "queue" => Command::Commands(commands::decode_action(value)?),
        "planning" => Command::Planning {
            tab: tab()?,
            on: value["on"].as_bool()?,
        },
        "processes" => Command::Processes(
            value["tabs"]
                .as_array()?
                .iter()
                .filter_map(Value::as_u64)
                .collect(),
        ),
        "agent" => Command::Agent(session::decode_action(value)?),
        "launch" => Command::Launch {
            tab: tab()?,
            cwd: value["cwd"].as_str()?.into(),
        },
        "close" => Command::Close { tab: tab()? },
        "show" => Command::Show(tab()),
        "resize" => Command::Resize {
            columns: number(&value["columns"])?,
            rows: number(&value["rows"])?,
        },
        "key" => Command::Key(KeyPress {
            key: value["key"].as_str()?.into(),
            text: value["text"].as_str().map(Into::into),
            control: value["control"].as_bool()?,
            alt: value["alt"].as_bool()?,
            shift: value["shift"].as_bool()?,
            platform: value["platform"].as_bool()?,
        }),
        "enter" => Command::Enter { tab: tab()? },
        "relay" => Command::Relay {
            tab: tab()?,
            text: value["text"].as_str()?.into(),
        },
        "paste" => Command::Paste(value["text"].as_str()?.into()),
        "scroll" => Command::Scroll(i32::try_from(value["lines"].as_i64()?).ok()?),
        "wheel" => Command::Wheel {
            lines: i32::try_from(value["lines"].as_i64()?).ok()?,
            at: read_point(&value["at"])?,
        },
        "select" => Command::Select(match read_point(&value["start"]) {
            Some(at) => Selecting::Start(at, number(&value["clicks"])?),
            None => Selecting::Extend(read_point(&value["extend"])?),
        }),
        "mouse" => Command::Mouse {
            button: [MouseButton::Left, MouseButton::Middle, MouseButton::Right]
                .into_iter()
                .find(|b| value["button"] == button_name(*b))?,
            action: [
                MouseAction::Press,
                MouseAction::Drag,
                MouseAction::Release,
                MouseAction::Move,
            ]
            .into_iter()
            .find(|a| value["action"] == action_name(*a))?,
            at: read_point(&value["at"])?,
            alt: value["alt"].as_bool()?,
            control: value["control"].as_bool()?,
        },
        "copy" => Command::Copy,
        "shutdown" => Command::Shutdown,
        "notes" => Command::Notes {
            id: number(&value["id"])?,
            tab: tab()?,
            text: value["text"].as_str()?.into(),
        },
        _ => return None,
    })
}

fn state(state: TabState) -> Value {
    match state {
        TabState::Starting => json!("starting"),
        TabState::Live => json!("live"),
        TabState::Ended(code) => json!({"ended": code}),
        TabState::Interrupted => json!("interrupted"),
    }
}

fn read_state(value: &Value) -> Option<TabState> {
    Some(match value.as_str() {
        Some("starting") => TabState::Starting,
        Some("live") => TabState::Live,
        Some("interrupted") => TabState::Interrupted,
        Some(_) => return None,
        None => TabState::Ended(
            value
                .get("ended")?
                .as_i64()
                .and_then(|c| i32::try_from(c).ok()),
        ),
    })
}

fn color(color: Color) -> Value {
    match color {
        Color::Default => Value::Null,
        Color::Indexed(index) => json!(index),
        Color::Rgb(r, g, b) => json!([r, g, b]),
    }
}

fn read_color(value: &Value) -> Option<Color> {
    Some(match value {
        Value::Null => Color::Default,
        Value::Array(rgb) => Color::Rgb(
            number(rgb.first()?)?,
            number(rgb.get(1)?)?,
            number(rgb.get(2)?)?,
        ),
        index => Color::Indexed(number(index)?),
    })
}

fn run(run: &Run) -> Value {
    let s = run.style;
    let flags = [
        s.bold,
        s.italic,
        s.underline,
        s.strike,
        s.dim,
        s.inverse,
        s.selected,
        s.cursor,
    ]
    .iter()
    .rev()
    .fold(0_u8, |bits, on| bits << 1 | u8::from(*on));
    json!([
        run.column,
        run.cells,
        run.text,
        color(s.fg),
        color(s.bg),
        flags
    ])
}

fn read_run(value: &Value) -> Option<Run> {
    let flags: u8 = number(&value[5])?;
    let on = |bit: u8| flags & (1 << bit) != 0;
    Some(Run {
        column: number(&value[0])?,
        cells: number(&value[1])?,
        text: value[2].as_str()?.into(),
        style: Style {
            fg: read_color(&value[3])?,
            bg: read_color(&value[4])?,
            bold: on(0),
            italic: on(1),
            underline: on(2),
            strike: on(3),
            dim: on(4),
            inverse: on(5),
            selected: on(6),
            cursor: on(7),
        },
    })
}

pub fn activity(activity: Activity) -> &'static str {
    match activity {
        Activity::Working => "working",
        Activity::AwaitingReply => "awaiting",
        Activity::Done => "done",
        Activity::Error => "error",
    }
}

pub fn read_activity(value: &Value) -> Option<Activity> {
    Activity::ALL.into_iter().find(|a| *value == activity(*a))
}

/// An agent or activity this build does not know is shown as none.
pub fn read_presence(value: &Value) -> Option<Presence> {
    let agent = value["agent"].as_str()?;
    Some(Presence {
        agent: Agent::from_command(agent)?,
        activity: read_activity(&value["activity"]),
    })
}

/// `None` for what only the window itself reports.
pub fn encode_update(update: &Update) -> Option<Value> {
    Some(match update {
        Update::ShutDown => json!({"is": "shutdown"}),
        Update::Link(_) => return None,
        Update::Spawn {
            folder,
            name,
            spawner,
            agent,
        } => json!({
            "is": "spawn", "folder": folder.to_string_lossy(), "name": name, "spawner": spawner,
            "agent": agent.map(Agent::command),
        }),
        Update::Confirm { tab, text } => json!({"is": "confirm", "tab": tab, "text": text}),
        Update::Relayed(tab) => json!({"is": "relayed", "tab": tab}),
        Update::Dismiss(tab) => json!({"is": "dismiss", "tab": tab}),
        Update::Closed(tab) => json!({"is": "closed", "tab": tab}),
        Update::Snapshot(records) => {
            let records: Vec<Value> = records
                .iter()
                .map(|(tab, s)| json!([tab, state(*s)]))
                .collect();
            json!({"is": "snapshot", "records": records})
        }
        Update::SessionProfile(tab, profile) => {
            json!({"is": "session-profile", "tab": tab, "profile": profile})
        }
        Update::State(tab, s) => json!({"is": "state", "tab": tab, "state": state(*s)}),
        Update::Screen(tab, screen) => {
            let lines: Vec<Vec<Value>> = screen
                .lines
                .iter()
                .map(|line| line.iter().map(run).collect())
                .collect();
            json!({
                "is": "screen", "tab": tab, "columns": screen.columns, "rows": screen.rows,
                "scrolled": screen.scrolled, "history": screen.history, "lines": lines,
                "mouse": screen.mouse, "cwd": screen.cwd,
            })
        }
        Update::Agent(tab, presence) => json!({
            "is": "agent", "tab": tab,
            "agent": presence.map(|p| p.agent.command()),
            "activity": presence.and_then(|p| p.activity).map(activity),
        }),
        Update::Free(tab, folder) => json!({
            "is": "free", "tab": tab,
            "folder": folder.as_ref().map(|f| f.to_string_lossy()),
        }),
        Update::Conversation(tab, conversation) => session::encode_conversation(*tab, conversation),
        Update::Resumable(tab, session) => {
            json!({"is": "resumable", "tab": tab, "session": session})
        }
        Update::Copied(text) => json!({"is": "copied", "text": text}),
        Update::Commands(entries, limit) => commands::encode_entries("commands", entries, *limit),
        Update::Planning(tabs) => json!({"is":"planning","tabs":tabs}),
        Update::Yolo(on) => json!({"is": "yolo", "on": on}),
        Update::AcceptEdits(on) => json!({"is": "edits", "on": on}),
        Update::Processes(tabs) => {
            let tabs: Vec<Value> = tabs
                .iter()
                .map(|(tab, found)| json!([tab, super::agents::commands_value(found)]))
                .collect();
            json!({"is": "processes", "tabs": tabs})
        }
        Update::Notes(_, Err(Undelivered::Disconnected)) => return None,
        Update::Notes(id, told) => json!({
            "is": "notes", "id": id,
            "refused": match told {
                Err(Undelivered::Refused(why)) => Some(refusal_code(*why)),
                _ => None,
            },
        }),
        Update::Failed(Fault::MissingFolder(path)) => {
            json!({"is": "failed", "folder": path.to_string_lossy()})
        }
        Update::Failed(Fault::PasteTooLarge) => json!({"is": "failed", "paste": true}),
        Update::Failed(Fault::NoIntegratedAgents) => return None,
        Update::Failed(Fault::AgentNotStarted { tab, why }) => {
            json!({"is": "failed", "agent": tab, "why": why})
        }
        Update::Failed(Fault::Service(why)) => json!({"is": "failed", "why": why}),
    })
}

pub fn decode_update(value: &Value) -> Option<Update> {
    Some(match value["is"].as_str()? {
        "snapshot" => Update::Snapshot(
            value["records"]
                .as_array()?
                .iter()
                .map(|r| Some((number(&r[0])?, read_state(&r[1])?)))
                .collect::<Option<_>>()?,
        ),
        "shutdown" => Update::ShutDown,
        "session-profile" => Update::SessionProfile(
            number(&value["tab"])?,
            value["profile"].as_str()?.to_owned(),
        ),
        "state" => Update::State(number(&value["tab"])?, read_state(&value["state"])?),
        "spawn" => Update::Spawn {
            folder: value["folder"].as_str()?.into(),
            name: value["name"].as_str()?.into(),
            // Added later: a service from before sends none.
            spawner: number(&value["spawner"]),
            agent: value["agent"].as_str().and_then(Agent::from_command),
        },
        "confirm" => Update::Confirm {
            tab: number(&value["tab"])?,
            text: value["text"].as_str().map(Into::into),
        },
        "relayed" => Update::Relayed(number(&value["tab"])?),
        "dismiss" => Update::Dismiss(number(&value["tab"])?),
        "closed" => Update::Closed(number(&value["tab"])?),
        "processes" => Update::Processes(
            value["tabs"]
                .as_array()?
                .iter()
                .filter_map(|t| Some((t[0].as_u64()?, super::agents::read_commands(&t[1]))))
                .collect(),
        ),
        "planning" => Update::Planning(
            value["tabs"]
                .as_array()?
                .iter()
                .map(Value::as_u64)
                .collect::<Option<_>>()?,
        ),
        "yolo" => Update::Yolo(value["on"].as_bool()?),
        "edits" => Update::AcceptEdits(value["on"].as_bool()?),
        "commands" => Update::Commands(
            commands::decode_entries(&value["entries"]),
            commands::decode_limit(value),
        ),
        "screen" => {
            let lines = value["lines"]
                .as_array()?
                .iter()
                .map(|line| line.as_array()?.iter().map(read_run).collect())
                .collect::<Option<_>>()?;
            let screen = Screen {
                columns: number(&value["columns"])?,
                rows: number(&value["rows"])?,
                scrolled: number(&value["scrolled"])?,
                // Added later: a service from before sends none, and no bar is shown.
                history: number(&value["history"]).unwrap_or(0),
                // Added later too: without it, clicks select text.
                mouse: value["mouse"].as_bool().unwrap_or(false),
                cwd: value["cwd"].as_str().map(Into::into),
                lines,
            };
            Update::Screen(number(&value["tab"])?, Arc::new(screen))
        }
        "agent" => Update::Agent(number(&value["tab"])?, read_presence(value)),
        "free" => Update::Free(
            number(&value["tab"])?,
            value["folder"].as_str().map(Into::into),
        ),
        "conversation" => Update::Conversation(
            number(&value["tab"])?,
            Arc::new(session::decode_conversation(value)?),
        ),
        "resumable" => Update::Resumable(
            number(&value["tab"])?,
            value["session"].as_str().map(String::from),
        ),
        "copied" => Update::Copied(value["text"].as_str()?.into()),
        "notes" => Update::Notes(
            number(&value["id"])?,
            match &value["refused"] {
                Value::Null => Ok(()),
                // A reason this build does not know is no answer: never a delivery.
                why => Err(Undelivered::Refused(read_refusal(why.as_str()?)?)),
            },
        ),
        "failed" => Update::Failed(if let Some(folder) = value["folder"].as_str() {
            Fault::MissingFolder(folder.into())
        } else if value["paste"] == true {
            Fault::PasteTooLarge
        } else if let Some(tab) = number(&value["agent"]) {
            Fault::AgentNotStarted {
                tab,
                why: value["why"].as_str()?.into(),
            }
        } else {
            Fault::Service(value["why"].as_str()?.into())
        }),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn planning_is_scoped_to_a_tab_and_reports_the_active_tabs() {
        let request = json!({"do":"planning","tab":9,"on":true});
        assert_eq!(
            encode_command(&decode_command(&request).unwrap()),
            Some(request)
        );
        assert!(decode_command(&json!({"do":"planning","tab":9})).is_none());
        let state = json!({"is":"planning","tabs":[9,12]});
        assert_eq!(encode_update(&decode_update(&state).unwrap()), Some(state));
    }

    #[test]
    fn a_frame_is_its_length_then_json_and_reads_back() {
        let mut bytes = Vec::new();
        write_frame(&mut bytes, &json!({"a": 1})).unwrap();
        assert_eq!(&bytes[..4], &[7, 0, 0, 0]);
        let mut input = bytes.as_slice();
        assert_eq!(read_frame(&mut input).unwrap(), json!({"a": 1}));
        assert!(read_frame(&mut input).is_err());

        let mut truncated: &[u8] = &[9, 0, 0, 0, b'{'];
        assert!(read_frame(&mut truncated).is_err());
        let mut oversized: &[u8] = &[255, 255, 255, 255];
        assert!(read_frame(&mut oversized).is_err());
    }

    /// Run with `-- --ignored --nocapture`: a burst of colored output parsed, then what one
    /// frame of a large window costs on both sides of the socket.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn measure_an_output_burst_and_a_frame() {
        use crate::terminal::emulator::Emulator;
        use std::time::Instant;

        let line: String = (0..40)
            .map(|i| format!("\x1b[3{}mword{i:02} ", i % 8))
            .collect::<String>()
            + "\r\n";
        let burst = line.repeat(4000);
        let mut emulator = Emulator::new(200, 60);
        let start = Instant::now();
        for chunk in burst.as_bytes().chunks(4096) {
            emulator.feed(chunk);
        }
        let parsed = start.elapsed();

        let frames = 100;
        let mut spent = [std::time::Duration::ZERO; 3];
        let mut bytes = Vec::new();
        for _ in 0..frames {
            let start = Instant::now();
            let update = Update::Screen(1, Arc::new(emulator.screen()));
            spent[0] += start.elapsed();
            let start = Instant::now();
            bytes.clear();
            write_frame(&mut bytes, &encode_update(&update).unwrap()).unwrap();
            spent[1] += start.elapsed();
            let start = Instant::now();
            let read = read_frame(&mut bytes.as_slice()).unwrap();
            assert!(decode_update(&read).is_some());
            spent[2] += start.elapsed();
        }
        println!(
            "parse {} KiB: {parsed:?}; per frame of 200x60: screen {:?}, encode {:?}, decode {:?}, {} KiB",
            burst.len() / 1024,
            spent[0] / frames,
            spent[1] / frames,
            spent[2] / frames,
            bytes.len() / 1024
        );
    }

    #[test]
    fn a_run_keeps_every_style_flag_including_the_cursor() {
        let cell = Run {
            column: 1,
            cells: 1,
            text: "x".into(),
            style: Style {
                inverse: true,
                cursor: true,
                ..Style::default()
            },
        };
        assert_eq!(read_run(&run(&cell)), Some(cell));
    }

    #[test]
    fn every_command_the_service_receives_round_trips() {
        let at = SelectPoint {
            column: 3,
            row: 2,
            right_half: true,
        };
        let key = KeyPress {
            key: "c".into(),
            text: Some("c".into()),
            control: true,
            ..KeyPress::default()
        };
        for command in [
            Command::Connect,
            Command::SessionProfile {
                tab: 3,
                profile: "Mixed".into(),
            },
            Command::Launch {
                tab: 4,
                cwd: "/w".into(),
            },
            Command::Close { tab: 4 },
            Command::Show(Some(4)),
            Command::Show(None),
            Command::Resize {
                columns: 90,
                rows: 20,
            },
            Command::Key(key),
            Command::Paste("a\nb".into()),
            Command::Enter { tab: 2 },
            Command::Relay {
                tab: 2,
                text: "a\nb".into(),
            },
            Command::Scroll(-3),
            Command::Wheel { lines: 2, at },
            Command::Select(Selecting::Start(at, 2)),
            Command::Select(Selecting::Extend(at)),
            Command::Mouse {
                button: MouseButton::Middle,
                action: MouseAction::Release,
                at,
                alt: true,
                control: false,
            },
            Command::Mouse {
                button: MouseButton::Left,
                action: MouseAction::Move,
                at,
                alt: false,
                control: true,
            },
            Command::Copy,
            Command::Processes(vec![4, 9]),
        ] {
            let sent = encode_command(&command).expect("sent");
            assert_eq!(decode_command(&sent), Some(command));
        }
    }

    #[test]
    fn screens_states_and_faults_round_trip() {
        let screen = Screen {
            columns: 10,
            rows: 1,
            scrolled: 2,
            history: 7,
            mouse: true,
            cwd: Some("/w".into()),
            lines: vec![vec![Run {
                column: 1,
                cells: 2,
                text: "漢".into(),
                style: Style {
                    fg: Color::Indexed(1),
                    bg: Color::Rgb(1, 2, 3),
                    bold: true,
                    selected: true,
                    ..Style::default()
                },
            }]],
        };
        let sent = encode_update(&Update::Screen(7, Arc::new(screen.clone()))).unwrap();
        assert!(matches!(
            decode_update(&sent),
            Some(Update::Screen(7, read)) if *read == screen
        ));
        for s in [
            TabState::Live,
            TabState::Ended(None),
            TabState::Ended(Some(7)),
            TabState::Interrupted,
        ] {
            let sent = encode_update(&Update::Snapshot(vec![(1, s)])).unwrap();
            assert!(matches!(
                decode_update(&sent),
                Some(Update::Snapshot(r)) if r == [(1, s)]
            ));
        }
        for agent in Agent::ALL {
            for activity in Activity::ALL.map(Some).into_iter().chain([None]) {
                let presence = Some(Presence { agent, activity });
                let sent = encode_update(&Update::Agent(3, presence)).unwrap();
                assert!(matches!(
                    decode_update(&sent),
                    Some(Update::Agent(3, read)) if read == presence
                ));
            }
        }
        for folder in [None, Some("/a b".into())] {
            let sent = encode_update(&Update::Free(3, folder.clone())).unwrap();
            assert!(matches!(decode_update(&sent), Some(Update::Free(3, read)) if read == folder));
        }
        let sent = encode_update(&Update::Agent(3, None)).unwrap();
        assert!(matches!(decode_update(&sent), Some(Update::Agent(3, None))));
        for spawner in [None, Some(4)] {
            let spawn = Update::Spawn {
                agent: Some(Agent::Pi),
                folder: "/w".into(),
                name: "w".into(),
                spawner,
            };
            let sent = encode_update(&spawn).unwrap();
            assert!(matches!(
                decode_update(&sent),
                Some(Update::Spawn { spawner: read, .. }) if read == spawner
            ));
        }
        let fault = Fault::MissingFolder("/gone".into());
        let sent = encode_update(&Update::Failed(fault.clone())).unwrap();
        assert!(matches!(decode_update(&sent), Some(Update::Failed(f)) if f == fault));
    }
}
