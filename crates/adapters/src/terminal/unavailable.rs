//! There are no terminals on this system yet: the window is told why, and nothing is stored.
use std::{
    collections::HashMap,
    ffi::OsString,
    io,
    sync::{Mutex, PoisonError},
};

use pr00fview_core::ports::terminal::{
    Command, Link, SavedList, TerminalHost, Unavailable, Update, Wake,
};

#[path = "agents/answers.rs"]
mod answers;

const WHY: &str = "Terminals are not available on Windows yet";

/// The argument that starts this program as the terminal service.
pub const SERVICE_ARGUMENT: &str = "--terminal-service";

pub type Env = HashMap<OsString, OsString>;

pub mod agents {
    use super::Env;
    pub use super::answers::*;

    pub fn list(_: &Env) -> Result<Agents, Error> {
        Err(Error::Outside)
    }

    pub fn tell(_: &Env, _: u64, _: &str) -> Result<(), Error> {
        Err(Error::Outside)
    }
}

struct Host(Mutex<Vec<Update>>);

impl TerminalHost for Host {
    fn send(&self, _: Command) {}

    fn poll(&self) -> Vec<Update> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn on_update(&self, wake: Wake) {
        wake();
    }
}

pub fn start_for_user() -> (SavedList, Box<dyn TerminalHost>) {
    let why = Update::Link(Link::Unavailable(Unavailable::Failed(WHY.into())));
    let host = Host(Mutex::new(vec![why]));
    (SavedList::default(), Box::new(host))
}

pub fn serve_for_user() -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::Unsupported, WHY))
}
