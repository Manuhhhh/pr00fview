//! The window's side of the service: one thread that connects, starting the service when
//! none answers, forwards requests and collects what comes back. Nothing typed is queued
//! for later.

use super::{
    Config, Message, Outbox,
    endpoint::{self, Address, Stream},
    store::Store,
    wire,
};
#[cfg(test)]
use pr00fview_core::domain::profile::Setup;
use pr00fview_core::domain::profile::{Profile, SELECTED_PREFERENCE, Tuning};
use pr00fview_core::domain::{agent::Agent, terminal::TabState};
use pr00fview_core::ports::terminal::{
    AgentCommand, Command, CommandAction, Fault, Link, Unavailable, Undelivered, Update,
};
use serde_json::Value;
use std::{
    collections::HashSet,
    io,
    net::Shutdown,
    process::Stdio,
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};

const FIRST_RETRY: Duration = Duration::from_millis(300);
const LAST_RETRY: Duration = Duration::from_secs(5);
/// The wait before looking for a service that was ended on purpose.
const AFTER_SHUTDOWN: Duration = Duration::from_secs(10);
/// Longer than a service takes to kill what a closed tab ran, agents included, for one
/// that does not tell when it did.
const OLD_CLOSING: Duration = Duration::from_secs(6);
/// Longer than the service takes to start or answer.
const TIMEOUT: Duration = Duration::from_secs(5);

enum Connection {
    Idle,
    Up { stream: Stream, generation: u64 },
    Retrying { at: Instant, delay: Duration },
    Unavailable,
}

pub(super) struct Client {
    config: Config,
    store: Option<Store>,
    sender: Sender<Message>,
    outbox: Arc<Mutex<Outbox>>,
    connection: Connection,
    shown: Option<u64>,
    size: Option<(u16, u16)>,
    generation: u64,
    /// Shells asked for on this connection and not answered yet: a snapshot taken before
    /// the service read the request does not list them, and they are not gone.
    launching: HashSet<u64>,
    /// The connected service holds integrated agents.
    acp: bool,
    acp_profiles: bool,
    native_agents: Vec<Agent>,
    agent_restart: bool,
    agent_resume: bool,
    /// It starts a chat with the model and effort asked for.
    agent_tuning: bool,
    profile_resume: bool,
    /// It tells when a closed tab's processes are gone.
    closed: bool,
    /// Each session keeps a profile of its own.
    session_profiles: bool,
    agent_mode: bool,
    command_kinds: bool,
    command_args: bool,
    /// Apply a disconnected choice of Ask before the service restores permissions.
    ask_on_connect: bool,
    supports_ask_on_connect: bool,
    /// The connected service ends everything when asked.
    shutdown: bool,
    /// It was asked to, and has not left yet.
    stopping: bool,
    /// It said it is ending because some window asked it to.
    ending: bool,
}

/// Starts the service apart, so closing the window or its terminal spares it.
fn start_service(config: &Config) -> io::Result<()> {
    let (program, arguments) = config
        .service
        .split_first()
        .ok_or_else(|| io::Error::other("No service program"))?;
    let mut command = std::process::Command::new(program);
    command
        .args(arguments)
        .env_clear()
        .envs(endpoint::shell_env(&config.env))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = endpoint::spawn_apart(&mut command, &config.env)?;
    // Reaped here if it exits first, as a second service does at once.
    thread::spawn(move || child.wait());
    Ok(())
}

fn connect(config: &Config, address: &Address) -> io::Result<Stream> {
    let deadline = Instant::now() + TIMEOUT;
    let mut started: Option<Instant> = None;
    loop {
        match endpoint::connect(address) {
            Ok(stream) => return Ok(stream),
            Err(e) if Instant::now() > deadline => return Err(e),
            Err(_) => {
                // Again after a while: a service that was just exiting refuses the new one.
                if started.is_none_or(|at| at.elapsed() > Duration::from_millis(500)) {
                    start_service(config)?;
                    started = Some(Instant::now());
                }
                thread::sleep(Duration::from_millis(1));
            }
        }
    }
}

impl Client {
    pub(super) fn new(
        config: Config,
        store: Option<Store>,
        sender: Sender<Message>,
        outbox: Arc<Mutex<Outbox>>,
    ) -> Self {
        Self {
            config,
            store,
            sender,
            outbox,
            connection: Connection::Idle,
            shown: None,
            size: None,
            generation: 0,
            launching: HashSet::new(),
            acp: false,
            acp_profiles: false,
            native_agents: Vec::new(),
            agent_restart: false,
            agent_resume: false,
            agent_tuning: false,
            profile_resume: false,
            closed: false,
            session_profiles: false,
            agent_mode: false,
            command_kinds: false,
            command_args: false,
            ask_on_connect: false,
            supports_ask_on_connect: false,
            shutdown: false,
            stopping: false,
            ending: false,
        }
    }

    pub(super) fn run(mut self, received: Receiver<Message>) {
        loop {
            let message = match self.connection {
                Connection::Retrying { at, .. } => {
                    received.recv_timeout(at.saturating_duration_since(Instant::now()))
                }
                _ => received.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match message {
                Ok(Message::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(Message::Command(command)) => self.command(command),
                Ok(Message::Received(generation, value)) => self.received(generation, &value),
                Ok(Message::Lost(generation)) => {
                    if self.current() == Some(generation) {
                        self.lost();
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.retry();
        }
        self.disconnect();
    }

    fn current(&self) -> Option<u64> {
        match self.connection {
            Connection::Up { generation, .. } => Some(generation),
            _ => None,
        }
    }

    fn push(&self, update: Update) {
        let mut outbox = self.outbox.lock().unwrap_or_else(PoisonError::into_inner);
        match update {
            Update::Screen(tab, screen) => outbox.screen = Some((tab, screen)),
            update => outbox.updates.push(update),
        }
        if let Some(wake) = &outbox.wake {
            wake();
        }
    }

    fn disconnect(&mut self) {
        if let Connection::Up { stream, .. } = &self.connection {
            let _ = stream.shutdown(Shutdown::Both);
        }
        self.connection = Connection::Idle;
        // What was asked of the lost connection will not be answered.
        self.launching.clear();
    }

    fn lost(&mut self) {
        self.disconnect();
        // Asked to end: its leaving is the answer, and nothing starts another here.
        if std::mem::take(&mut self.stopping) {
            self.ending = false;
            self.push(Update::ShutDown);
            return;
        }
        // Another window asked: it brings the new version's service back, and this one
        // only looks for it later.
        let delay = match std::mem::take(&mut self.ending) {
            true => AFTER_SHUTDOWN,
            false => FIRST_RETRY,
        };
        self.connection = Connection::Retrying {
            at: Instant::now() + delay,
            delay,
        };
        self.push(Update::Link(Link::Reconnecting));
    }

    fn retry(&mut self) {
        let Connection::Retrying { at, delay } = self.connection else {
            return;
        };
        if at <= Instant::now() && !self.connect() {
            self.connection = Connection::Retrying {
                at: Instant::now() + delay,
                delay: (delay * 2).min(LAST_RETRY),
            };
        }
    }

    fn supports_profile(&self, agent: Agent) -> bool {
        self.acp_profiles && (!wire::NATIVE.contains(&agent) || self.native_agents.contains(&agent))
    }

    fn open(&mut self, list: &str) -> Result<Stream, Unavailable> {
        let failed = |e: io::Error| Unavailable::Failed(e.to_string());
        let address = endpoint::prepare(&self.config.env).map_err(failed)?;
        let mut stream = connect(&self.config, &address).map_err(failed)?;
        stream.set_write_timeout(Some(TIMEOUT)).map_err(failed)?;
        stream.set_read_timeout(Some(TIMEOUT)).map_err(failed)?;
        wire::write_frame(&mut stream, &wire::hello(list)).map_err(failed)?;
        let welcome = wire::read_frame(&mut stream).map_err(failed)?;
        match welcome["welcome"].as_u64() {
            Some(wire::VERSION) => {}
            // Its terminals are left alone; they end when their programs do.
            other => return Err(Unavailable::Incompatible(other.unwrap_or_default())),
        }
        self.acp = welcome["acp"] == true;
        self.agent_restart = welcome["agent_restart"] == true;
        self.profile_resume = welcome["profile_resume"] == true;
        self.session_profiles = welcome["session_profiles"] == true;
        self.agent_resume = welcome["agent_resume"] == true;
        self.agent_tuning = welcome["agent_tuning"] == true;
        self.agent_mode = welcome["agent_mode"] == true;
        self.command_args = welcome["command_args"] == true;
        self.command_kinds = welcome["command_kinds"] == true;
        self.supports_ask_on_connect = welcome["ask_on_connect"] == true;
        self.shutdown = welcome["shutdown"] == true;
        self.closed = welcome["closed"] == true;
        self.acp_profiles = welcome["acp_profiles"] == true;
        self.native_agents = welcome["native_agents"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|agent| Agent::from_command(agent.as_str()?))
            .collect();
        stream.set_read_timeout(None).map_err(failed)?;
        Ok(stream)
    }

    /// False when the attempt should be repeated.
    fn connect(&mut self) -> bool {
        // Without the list nothing can be named; `start` already said why.
        let Some(list) = self.store.as_ref().map(|s| s.list_id.clone()) else {
            return true;
        };
        let retrying = matches!(self.connection, Connection::Retrying { .. });
        let opened = self.open(&list).and_then(|stream| {
            let reader = stream
                .try_clone()
                .map_err(|e| Unavailable::Failed(e.to_string()))?;
            Ok((stream, reader))
        });
        match opened {
            Ok((stream, mut reader)) => {
                self.generation += 1;
                let generation = self.generation;
                let sender = self.sender.clone();
                thread::spawn(move || {
                    while let Ok(value) = wire::read_frame(&mut reader) {
                        if sender.send(Message::Received(generation, value)).is_err() {
                            return;
                        }
                    }
                    let _ = sender.send(Message::Lost(generation));
                });
                self.connection = Connection::Up { stream, generation };
                self.push(Update::Link(Link::Connected));
                if let Some((columns, rows)) = self.size {
                    self.request(&Command::Resize { columns, rows });
                }
                self.request(&Command::Connect);
                if self.ask_on_connect {
                    if !self.supports_ask_on_connect {
                        self.request(&Command::Commands(CommandAction::AcceptEdits(false)));
                    }
                    self.ask_on_connect = self.current().is_none();
                }
                if self.shown.is_some() {
                    self.request(&Command::Show(self.shown));
                }
                true
            }
            Err(Unavailable::Failed(_)) if retrying => false,
            Err(why) => {
                self.connection = Connection::Unavailable;
                self.push(Update::Link(Link::Unavailable(why)));
                true
            }
        }
    }

    /// Sends one request; without a connection it is dropped.
    fn request(&mut self, command: &Command) {
        let Connection::Up { stream, .. } = &mut self.connection else {
            return;
        };
        let Some(mut message) = wire::encode_command(command) else {
            return;
        };
        if self.ask_on_connect && matches!(command, Command::Connect) {
            message["ask"] = true.into();
        }
        if wire::write_frame(stream, &message).is_err() {
            self.lost();
        }
    }

    fn command(&mut self, command: Command) {
        match &command {
            Command::Save(list) => {
                if let Some(Err(e)) = self.store.as_ref().map(|s| s.save(list)) {
                    self.push(Update::Failed(Fault::Service(e.to_string())));
                }
                return;
            }
            Command::Shutdown => {
                if !matches!(self.connection, Connection::Up { .. }) {
                    self.connect();
                }
                if matches!(self.connection, Connection::Up { .. }) && self.shutdown {
                    self.stopping = true;
                    self.request(&command);
                } else {
                    self.push(Update::ShutDown);
                }
                return;
            }
            Command::Connect => {
                if !matches!(self.connection, Connection::Up { .. }) {
                    self.connect();
                }
                return;
            }
            Command::Commands(CommandAction::AcceptEdits(false)) if self.current().is_none() => {
                self.ask_on_connect = true;
                if !matches!(self.connection, Connection::Retrying { .. }) {
                    self.connect();
                }
                return;
            }
            Command::Show(tab) => self.shown = *tab,
            Command::Resize { columns, rows } => self.size = Some((*columns, *rows)),
            Command::Launch { tab, .. }
            | Command::Agent(
                AgentCommand::Start { tab, .. } | AgentCommand::StartProfile { tab, .. },
            ) => {
                let tab = *tab;
                if matches!(self.connection, Connection::Idle | Connection::Unavailable) {
                    self.connect();
                }
                if matches!(command, Command::Agent(_))
                    && matches!(self.connection, Connection::Up { .. })
                    && (!self.acp
                        || matches!(&command, Command::Agent(AgentCommand::StartProfile { agent, .. })
                            if !self.supports_profile(*agent)))
                {
                    self.push(Update::Failed(Fault::NoIntegratedAgents));
                    self.push(Update::State(tab, TabState::Interrupted));
                    return;
                }
                // It would drop the model and effort asked for, and spend on another.
                if matches!(self.connection, Connection::Up { .. })
                    && !self.agent_tuning
                    && matches!(
                        &command,
                        Command::Agent(AgentCommand::StartProfile { tuning, resume: None, .. })
                            if dropped_by_old(tuning, &crate::profiles::active())
                    )
                {
                    self.push(Update::Failed(Fault::Service(
                        "The terminal service is older than this window; restart it to use this."
                            .into(),
                    )));
                    self.push(Update::State(tab, TabState::Interrupted));
                    return;
                }
                // Its workers would follow the default in place of the profile asked for.
                if matches!(self.connection, Connection::Up { .. })
                    && !self.session_profiles
                    && matches!(
                        &command,
                        Command::Agent(AgentCommand::StartProfile { profile: Some(asked), .. })
                            if !is_default_profile(asked)
                    )
                {
                    self.push(Update::Failed(Fault::Service(
                        "The terminal service is older than this window; restart it to use this."
                            .into(),
                    )));
                    self.push(Update::State(tab, TabState::Interrupted));
                    return;
                }
                // It would start another conversation in place of the saved one.
                if matches!(self.connection, Connection::Up { .. })
                    && matches!(
                        &command,
                        Command::Agent(AgentCommand::StartProfile {
                            agent, resume: Some(_), ..
                        }) if !self.agent_resume || (*agent != Agent::ClaudeCode && !self.profile_resume)
                    )
                {
                    self.push(Update::Failed(Fault::Service(
                        "The terminal service is older than this window; restart it to use this."
                            .into(),
                    )));
                    self.push(Update::State(tab, TabState::Interrupted));
                    return;
                }
                if matches!(self.connection, Connection::Up { .. }) {
                    self.launching.insert(tab);
                } else {
                    self.push(Update::State(tab, TabState::Interrupted));
                }
            }
            Command::SessionProfile { profile, .. } => {
                if matches!(self.connection, Connection::Idle | Connection::Unavailable) {
                    self.connect();
                }
                if matches!(self.connection, Connection::Up { .. }) && !self.session_profiles {
                    // Following the default is what it does anyway.
                    if !is_default_profile(profile) {
                        self.push(Update::Failed(Fault::Service(
                            "The terminal service is older than this window; restart it to use this."
                                .into(),
                        )));
                    }
                    return;
                }
            }
            // A service from before would not know what is asked.
            Command::Agent(AgentCommand::Restart { .. }) if !self.agent_restart => {
                self.push(Update::Failed(Fault::Service(
                    "The terminal service is older than this window; restart it to use this."
                        .into(),
                )));
                return;
            }
            Command::Agent(AgentCommand::Mode { .. }) if !self.agent_mode => {
                self.push(Update::Failed(Fault::Service(
                    "The terminal service is older than this window; restart it to use this."
                        .into(),
                )));
                return;
            }
            Command::Commands(action)
                if matches!(self.connection, Connection::Up { .. })
                    && match action {
                        CommandAction::Add { .. } => !self.command_kinds,
                        CommandAction::ApproveWithArgs { .. }
                        | CommandAction::AddWithArgs { .. }
                        | CommandAction::RunWithArgs { .. } => !self.command_args,
                        _ => false,
                    } =>
            {
                self.push(Update::Failed(Fault::Service(
                    "The terminal service is older than this window; restart it to use this."
                        .into(),
                )));
                return;
            }
            Command::Notes { id, .. } if !matches!(self.connection, Connection::Up { .. }) => {
                self.push(Update::Notes(*id, Err(Undelivered::Disconnected)));
                return;
            }
            _ => {}
        }
        self.request(&command);
        // Only what was sent ends: without a connection nothing is said.
        if let Command::Close { tab } = command
            && matches!(self.connection, Connection::Up { .. })
            && !self.closed
        {
            self.tell_closed_later(tab);
        }
    }

    fn tell_closed_later(&self, tab: u64) {
        let outbox = self.outbox.clone();
        thread::spawn(move || {
            thread::sleep(OLD_CLOSING);
            let mut outbox = outbox.lock().unwrap_or_else(PoisonError::into_inner);
            outbox.updates.push(Update::Closed(tab));
            if let Some(wake) = &outbox.wake {
                wake();
            }
        });
    }

    fn received(&mut self, generation: u64, value: &Value) {
        if self.current() == Some(generation)
            && let Some(mut update) = wire::decode_update(value)
        {
            // Told to the window that asked once the service is gone, not before.
            if matches!(update, Update::ShutDown) {
                self.ending = true;
                return;
            }
            match &mut update {
                Update::State(tab, _) => {
                    self.launching.remove(tab);
                }
                Update::Snapshot(records) => {
                    let unanswered: Vec<_> = self
                        .launching
                        .iter()
                        .filter(|tab| records.iter().all(|r| r.0 != **tab))
                        .map(|&tab| (tab, TabState::Starting))
                        .collect();
                    records.extend(unanswered);
                }
                _ => {}
            }
            self.push(update);
        }
    }
}
/// Whether `asked` is what a service without profiles of sessions runs anyway.
fn is_default_profile(asked: &str) -> bool {
    let stored = match crate::preferences::preference(SELECTED_PREFERENCE) {
        Ok(stored) => stored,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(_) => return false,
    };
    stored.trim() == asked.trim()
}

/// Whether a service that knows no profiles would leave out something chosen: the model
/// and effort of this chat, or the workers of the selected profile.
fn dropped_by_old(tuning: &Tuning, chosen: &io::Result<Option<Profile>>) -> bool {
    !tuning.is_default() || !matches!(chosen, Ok(None))
}

#[cfg(test)]
mod profile_tests {
    use super::*;

    #[test]
    fn an_old_service_is_given_no_chat_while_a_profile_is_chosen() {
        let plain = Tuning::default();
        assert!(!dropped_by_old(&plain, &Ok(None)));
        assert!(dropped_by_old(&plain, &Err(io::ErrorKind::NotFound.into())));
        let chosen = Profile {
            name: "Mixed".into(),
            orchestrator: Setup::plain(Agent::ClaudeCode),
            workers: Setup::plain(Agent::Codex),
        };
        assert!(dropped_by_old(&plain, &Ok(Some(chosen))));
    }
}
