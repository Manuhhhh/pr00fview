//! What a program inside one terminal may ask about the agents in the others, and the short
//! connection it asks through. A service from before does not answer.

use super::{
    endpoint::{self, Env},
    wire,
};
use pr00fview_core::domain::agent::Presence;
use serde_json::{Value, json};
use std::{
    ffi::OsStr,
    io,
    os::unix::net::UnixStream,
    path::PathBuf,
    time::{Duration, Instant},
};

/// Tells the programs of a terminal which one they are in.
pub const TERMINAL_VARIABLE: &str = "PR00FVIEW_TERMINAL";

/// Longer messages are refused, in bytes.
pub const MAX_MESSAGE: usize = 16 * 1024;

const TIMEOUT: Duration = Duration::from_secs(3);

/// The agent in another terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    pub tab: u64,
    pub presence: Presence,
    /// Where it runs, when the system tells.
    pub folder: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Agents {
    /// The terminal that asks.
    pub you: u64,
    /// In the order of their terminals.
    pub others: Vec<Peer>,
}

/// Why a message was not delivered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Yourself,
    TooLong,
    /// The terminal that writes is not running.
    UnknownSender,
    /// No agent is in front in that terminal.
    NoAgent,
    /// It waits for the user, and the text could answer it.
    AwaitingReply,
    /// It would not take the text as one paste.
    NotReady,
}

impl Refusal {
    const ALL: [Self; 6] = [
        Self::Yourself,
        Self::TooLong,
        Self::UnknownSender,
        Self::NoAgent,
        Self::AwaitingReply,
        Self::NotReady,
    ];

    fn code(self) -> &'static str {
        match self {
            Self::Yourself => "yourself",
            Self::TooLong => "long",
            Self::UnknownSender => "sender",
            Self::NoAgent => "nobody",
            Self::AwaitingReply => "awaiting",
            Self::NotReady => "unready",
        }
    }
}

#[derive(Debug)]
pub enum Error {
    /// Not in a terminal of Pr00fview, or in one from an earlier version.
    Outside,
    /// The service speaks another version, or does not know the question.
    Unsupported,
    Refused(Refusal),
    Io(io::Error),
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => Self::Unsupported,
            _ => Self::Io(e),
        }
    }
}

pub(super) enum Question {
    List { from: u64 },
    Tell { from: u64, to: u64, text: String },
}

pub(super) fn terminal_value(list: &str, tab: u64) -> String {
    format!("{tab}:{list}")
}

pub(super) fn decode_question(value: &Value) -> Option<Question> {
    let from = value["from"].as_u64();
    Some(match value["do"].as_str()? {
        "agents" => Question::List { from: from? },
        "tell" => Question::Tell {
            from: from?,
            to: value["to"].as_u64()?,
            text: value["text"].as_str()?.into(),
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

pub(super) fn encode_told(told: Result<(), Refusal>) -> Value {
    json!({"is": "told", "refused": told.err().map(Refusal::code)})
}

/// Asks the running service, never starting one, and waits for the answer called `is`.
fn ask(env: &Env, question: impl FnOnce(u64) -> Value, is: &str) -> Result<(u64, Value), Error> {
    let (tab, list) = env
        .get(OsStr::new(TERMINAL_VARIABLE))
        .and_then(|value| value.to_str()?.split_once(':'))
        .and_then(|(tab, list)| Some((tab.parse().ok()?, list)))
        .ok_or(Error::Outside)?;
    let mut stream = UnixStream::connect(endpoint::socket(&endpoint::prepare(env)?))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    wire::write_frame(&mut stream, &wire::hello(list))?;
    if wire::read_frame(&mut stream)?["welcome"] != wire::VERSION {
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
    Ok(Agents { you, others })
}

/// Leaves `text` in the prompt of the agent in terminal `to`, signed and not sent.
pub fn tell(env: &Env, to: u64, text: &str) -> Result<(), Error> {
    let question = |from| json!({"do": "tell", "from": from, "to": to, "text": text});
    let (_, answer) = ask(env, question, "told")?;
    match answer["refused"].as_str() {
        None => Ok(()),
        Some(code) => Err(Refusal::ALL
            .into_iter()
            .find(|r| r.code() == code)
            .map_or(Error::Unsupported, Error::Refused)),
    }
}
