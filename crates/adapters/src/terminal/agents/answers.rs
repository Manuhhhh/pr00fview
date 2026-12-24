//! What asking about the agents in other terminals can answer.
use std::{io, path::PathBuf};

use pr00fview_core::domain::agent::Presence;

/// Tells the programs of a terminal which one they are in.
pub const TERMINAL_VARIABLE: &str = "PR00FVIEW_TERMINAL";

/// Longer messages are refused, in bytes.
pub const MAX_MESSAGE: usize = 16 * 1024;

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
