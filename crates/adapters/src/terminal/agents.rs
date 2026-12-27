//! What a program inside one terminal may ask about the agents in the others, and the short
//! connection it asks through. A service from before does not answer.

mod answers;
pub use answers::*;
mod orchestration;
pub use orchestration::*;
mod commands;
pub use commands::*;
mod installed;
pub use installed::installed;

use super::read_kind;
use super::{
    endpoint::{self, Env},
    wire,
};
use pr00fview_core::domain::commands::Kind;
use serde_json::{Value, json};
use std::{
    ffi::OsStr,
    path::PathBuf,
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(3);

const REFUSALS: [Refusal; 6] = [
    Refusal::Yourself,
    Refusal::TooLong,
    Refusal::UnknownSender,
    Refusal::NoAgent,
    Refusal::AwaitingReply,
    Refusal::NotReady,
];

pub(super) fn refusal_code(refusal: Refusal) -> &'static str {
    match refusal {
        Refusal::Yourself => "yourself",
        Refusal::TooLong => "long",
        Refusal::UnknownSender => "sender",
        Refusal::NoAgent => "nobody",
        Refusal::AwaitingReply => "awaiting",
        Refusal::NotReady => "unready",
    }
}

pub(super) fn read_refusal(code: &str) -> Option<Refusal> {
    REFUSALS.into_iter().find(|r| refusal_code(*r) == code)
}

pub(super) enum Question {
    List {
        from: u64,
    },
    Tell {
        from: u64,
        to: u64,
        text: String,
    },
    Ready {
        from: u64,
        task: PathBuf,
    },
    Spawn {
        from: u64,
        folder: PathBuf,
        task: PathBuf,
    },
    Report {
        from: u64,
        text: String,
    },
    News {
        from: u64,
    },
    Folders,
    Close {
        from: u64,
        folder: Option<PathBuf>,
    },
    Status {
        from: u64,
        folder: Option<PathBuf>,
    },
    Command {
        from: u64,
        ask: Ask,
    },
}

/// What a program asks about the declared commands.
pub(super) enum Ask {
    Once {
        folder: PathBuf,
        command: String,
    },
    OnceStatus(u64),
    Declare {
        folder: PathBuf,
        label: String,
        command: String,
        overrides: bool,
        kind: Kind,
        allow_args: bool,
    },
    Run {
        args: Vec<String>,
        supports_args: bool,
        folder: PathBuf,
        label: String,
    },
    Stop(u64),
    /// With the folder that asks, to include what it inherits.
    List(Option<PathBuf>),
    /// Prune what was declared in this folder, which was removed.
    Forget(PathBuf),
}

fn decode_ask(value: &Value, supports_args: bool) -> Option<Ask> {
    let folder = || Some(value["folder"].as_str()?.into());
    let label = || Some(value["label"].as_str()?.into());
    Some(match value["what"].as_str()? {
        what @ ("declare" | "declare_args") if supports_args || what == "declare" => Ask::Declare {
            allow_args: what == "declare_args",
            folder: folder()?,
            label: label()?,
            command: value["command"].as_str()?.into(),
            overrides: value["overrides"].as_bool()?,
            kind: read_kind(&value["kind"], value["label"].as_str()?),
        },
        "once" if value.get("args").is_none() => Ask::Once {
            folder: folder()?,
            command: value["command"].as_str()?.into(),
        },
        "once_status" => Ask::OnceStatus(value["id"].as_u64()?),
        "run_args" if supports_args => Ask::Run {
            supports_args,
            args: wire::commands::read_args(value)?,
            folder: folder()?,
            label: label()?,
        },
        "run" if value.get("args").is_none() => Ask::Run {
            supports_args,
            args: Vec::new(),
            folder: folder()?,
            label: label()?,
        },
        "stop" => Ask::Stop(value["id"].as_u64()?),
        "list" => Ask::List(folder()),
        "forget" => Ask::Forget(folder().filter(|f: &PathBuf| f.is_absolute())?),
        _ => return None,
    })
}

pub(super) fn terminal_value(list: &str, tab: u64) -> String {
    format!("{tab}:{list}")
}

pub(super) fn decode_question(value: &Value, supports_args: bool) -> Option<Question> {
    let from = value["from"].as_u64();
    Some(match value["do"].as_str()? {
        "agents" => Question::List { from: from? },
        "command" => Question::Command {
            from: from?,
            ask: decode_ask(value, supports_args)?,
        },
        "tell" => Question::Tell {
            from: from?,
            to: value["to"].as_u64()?,
            text: value["text"].as_str()?.into(),
        },
        "ready" => Question::Ready {
            from: from?,
            task: value["task"].as_str()?.into(),
        },
        "spawn" => Question::Spawn {
            from: from?,
            folder: value["folder"].as_str()?.into(),
            task: value["task"].as_str()?.into(),
        },
        "report" => Question::Report {
            from: from?,
            text: value["text"].as_str()?.into(),
        },
        "news" => Question::News { from: from? },
        "folders" => Question::Folders,
        "close" => Question::Close {
            from: from?,
            folder: value["folder"].as_str().map(Into::into),
        },
        "status" => Question::Status {
            from: from?,
            folder: value["folder"].as_str().map(Into::into),
        },
        _ => return None,
    })
}

pub(super) fn encode_agents(agents: impl Iterator<Item = Peer>) -> Value {
    let agents: Vec<Value> = agents
        .map(|p| {
            json!({
                "tab": p.tab, "agent": p.presence.agent.command(),
                "activity": p.presence.activity.map(wire::activity),
                "folder": p.folder.as_ref().map(|f| f.to_string_lossy()),
            })
        })
        .collect();
    json!({"is": "agents", "agents": agents})
}

/// What became of a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Told {
    /// It waits in the prompt, for the user to send or delete.
    Left,
    /// It was sent to a worker of the caller.
    Submitted,
    /// It will be sent to a worker of the caller once that one can take it.
    Held,
}

pub(super) fn encode_told(told: Result<Told, Refusal>) -> Value {
    let how = told.ok().map(|told| match told {
        Told::Left => "left",
        Told::Submitted => "submitted",
        Told::Held => "held",
    });
    json!({"is": "told", "how": how, "refused": told.err().map(refusal_code)})
}

/// Asks the running service, never starting one, and waits for the answer called `is`.
fn ask(env: &Env, question: impl FnOnce(u64) -> Value, is: &str) -> Result<(u64, Value), Error> {
    ask_needing(env, None, question, is)
}

/// [`ask`], only of a service that says it can do `needs`: an older one would ignore it.
fn ask_needing(
    env: &Env,
    needs: Option<&str>,
    question: impl FnOnce(u64) -> Value,
    is: &str,
) -> Result<(u64, Value), Error> {
    let (tab, list) = env
        .get(OsStr::new(TERMINAL_VARIABLE))
        .and_then(|value| value.to_str()?.split_once(':'))
        .and_then(|(tab, list)| Some((tab.parse().ok()?, list)))
        .ok_or(Error::Outside)?;
    let mut stream = endpoint::connect(&endpoint::prepare(env)?)?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    wire::write_frame(&mut stream, &wire::hello(list))?;
    let welcome = wire::read_frame(&mut stream)?;
    if welcome["welcome"] != wire::VERSION || needs.is_some_and(|name| welcome[name] != true) {
        return Err(Error::Unsupported);
    }
    wire::write_frame(&mut stream, &question(tab))?;
    let deadline = Instant::now() + TIMEOUT;
    // The windows' news arrive here too.
    while Instant::now() < deadline {
        let answer = wire::read_frame(&mut stream)?;
        if answer["is"] == is {
            return Ok((tab, answer));
        }
    }
    Err(Error::Unsupported)
}

/// The agents in the other terminals of the list the caller's belongs to.
pub fn list(env: &Env) -> Result<Agents, Error> {
    list_with_planning(env).map(|(agents, _)| agents)
}

/// Also returns whether the calling agent should plan the task list for parallel work.
pub fn list_with_planning(env: &Env) -> Result<(Agents, bool), Error> {
    let (you, answer) = ask(env, |from| json!({"do": "agents", "from": from}), "agents")?;
    let others = answer["agents"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|peer| {
            Some(Peer {
                tab: peer["tab"].as_u64()?,
                presence: wire::read_presence(peer)?,
                folder: peer["folder"].as_str().map(Into::into),
            })
        })
        .collect();
    Ok((Agents { you, others }, answer["planning"] == true))
}

/// Every folder a terminal is in or was opened in, whatever its list, and those where a
/// worker is still to start.
pub fn folders(env: &Env) -> Result<Vec<PathBuf>, Error> {
    let (_, answer) = ask(
        env,
        |from| json!({"do": "folders", "from": from}),
        "folders",
    )?;
    let folders = answer["folders"].as_array().ok_or(Error::Unsupported)?;
    Ok(folders
        .iter()
        .filter_map(|f| f.as_str().map(Into::into))
        .collect())
}

pub(super) fn encode_folders(folders: &[PathBuf]) -> Value {
    let folders: Vec<_> = folders.iter().map(|f| f.to_string_lossy()).collect();
    json!({"is": "folders", "folders": folders})
}

/// Writes `text`, signed, to the agent in terminal `to`. It is sent only when that one is a
/// worker of the caller; otherwise it is left in its prompt.
pub fn tell(env: &Env, to: u64, text: &str) -> Result<Told, Error> {
    let question = |from| json!({"do": "tell", "from": from, "to": to, "text": text});
    let (_, answer) = ask(env, question, "told")?;
    if let Some(code) = answer["refused"].as_str() {
        return Err(read_refusal(code).map_or(Error::Unsupported, Error::Refused));
    }
    // A service that does not say how only ever leaves it.
    Ok(match answer["how"].as_str() {
        Some("submitted") => Told::Submitted,
        Some("held") => Told::Held,
        _ => Told::Left,
    })
}
