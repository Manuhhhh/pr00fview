//! Real terminals. A background service, this same program in a hidden mode, keeps the
//! processes and emulates their screens with `alacritty_terminal`; the window keeps the
//! list outside any repository and talks to the service from one worker thread.

pub mod agents;
mod catalog;
mod client;
mod emulator;
pub(crate) mod endpoint;
mod osc;
mod pty;
mod service;
mod status;
mod store;
mod wire;

pub use catalog::{agent_models, agent_models_in};

pub use endpoint::Env;
pub use service::serve;
pub(crate) use wire::commands::{
    declaration_value, line_value, read_declaration, read_kind, read_line,
};

use crate::preferences::config_dir;
use pr00fview_core::{
    domain::screen::Screen,
    ports::terminal::{Command, Link, SavedList, TerminalHost, Unavailable, Update, Wake},
};
use serde_json::Value;
use std::{
    ffi::OsString,
    io,
    path::PathBuf,
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{Sender, channel},
    },
    thread::JoinHandle,
    time::Duration,
};

/// The argument that starts this program as the terminal service.
pub const SERVICE_ARGUMENT: &str = "--terminal-service";

/// How long the service stays without windows or running programs.
const IDLE_EXIT: Duration = Duration::from_secs(5);

pub struct Config {
    /// The environment the service and its shells get.
    pub env: Env,
    /// The program and arguments that run the service.
    pub service: Vec<OsString>,
    /// Where the list is stored; `None` when the user has no configuration folder.
    pub folder: Option<PathBuf>,
}

enum Message {
    Command(Command),
    Received(u64, Value),
    Lost(u64),
    Stop,
}

/// What the window has not read yet. Only the newest screen is kept.
#[derive(Default)]
struct Outbox {
    updates: Vec<Update>,
    screen: Option<(u64, Arc<Screen>)>,
    /// Tells the window there is something to read.
    wake: Option<Wake>,
}

pub struct Host {
    commands: Sender<Message>,
    outbox: Arc<Mutex<Outbox>>,
    worker: Option<JoinHandle<()>>,
}

impl TerminalHost for Host {
    fn send(&self, command: Command) {
        let _ = self.commands.send(Message::Command(command));
    }

    fn poll(&self) -> Vec<Update> {
        let mut outbox = self.outbox.lock().unwrap_or_else(PoisonError::into_inner);
        let mut updates = std::mem::take(&mut outbox.updates);
        if let Some((tab, screen)) = outbox.screen.take() {
            updates.push(Update::Screen(tab, screen));
        }
        updates
    }

    fn on_update(&self, wake: Wake) {
        let mut outbox = self.outbox.lock().unwrap_or_else(PoisonError::into_inner);
        // What arrived before anyone listened must not wait for the next one.
        wake();
        outbox.wake = Some(wake);
    }
}

impl Drop for Host {
    /// Finishes what was asked, such as a last save, and disconnects. The service and its
    /// processes keep running.
    fn drop(&mut self) {
        let _ = self.commands.send(Message::Stop);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// The stored list and the connection to the service. When the list cannot be taken, the
/// host only says why, and nothing is overwritten.
pub fn start(config: Config) -> (SavedList, Host) {
    let outbox = Arc::new(Mutex::new(Outbox::default()));
    let (commands, received) = channel();
    let opened = match &config.folder {
        Some(folder) => store::Store::open(folder),
        None => Err(store::OpenError::Failed(
            "No user configuration directory".into(),
        )),
    };
    let (store, list, blocked) = match opened {
        Ok((store, list)) => (Some(store), list, None),
        Err(store::OpenError::Locked) => (None, SavedList::default(), Some(Unavailable::Locked)),
        Err(store::OpenError::Failed(why)) => {
            (None, SavedList::default(), Some(Unavailable::Failed(why)))
        }
    };
    if let Some(blocked) = blocked {
        let mut waiting = outbox.lock().unwrap_or_else(PoisonError::into_inner);
        waiting
            .updates
            .push(Update::Link(Link::Unavailable(blocked)));
    }
    let client = client::Client::new(config, store, commands.clone(), outbox.clone());
    let worker = std::thread::spawn(move || client.run(received));
    (
        list,
        Host {
            commands,
            outbox,
            worker: Some(worker),
        },
    )
}

/// The terminals of this user, from the process environment.
pub fn start_for_user() -> (SavedList, Box<dyn TerminalHost>) {
    let program = std::env::current_exe().map(PathBuf::into_os_string);
    let (list, host) = start(Config {
        env: std::env::vars_os().collect(),
        service: program
            .map(|p| vec![p, SERVICE_ARGUMENT.into()])
            .unwrap_or_default(),
        folder: config_dir().ok().map(|d| d.join("pr00fview")),
    });
    (list, Box::new(host))
}

/// The hidden mode of the program.
pub fn serve_for_user() -> io::Result<()> {
    serve(std::env::vars_os().collect(), IDLE_EXIT)
}
