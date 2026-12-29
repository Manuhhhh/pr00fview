//! The terminal service: a background process that owns the pseudoterminals and their
//! screens, so they survive the window. One thread holds the state and never blocks: every
//! descriptor has its own thread. Nothing its terminals show is written to disk or logged;
//! only what a declared command prints is kept, in its log.

use super::{
    agents::{self, MAX_MESSAGE, Refusal},
    emulator::Emulator,
    endpoint::{self, Env, Listener, Stream},
    pty, wire,
};
use crate::{acp, preferences, sound::LocalSounds};
use pr00fview_core::{
    domain::{
        agent::{Activity, Agent, Chime, Presence, Records, Role, chime, clean, letter},
        keys::{KeyPress, encode_key, encode_paste},
        session::Happened,
        terminal::TabState,
    },
    ports::{
        sound::Sounds,
        terminal::{Command, CommandAction, Fault, MouseAction, SelectPoint, Undelivered, Update},
    },
};
use serde_json::Value;
use std::{
    any::Any,
    collections::{HashMap, VecDeque},
    io::{self, Read, Write},
    net::Shutdown,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, PoisonError, Weak,
        mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel},
    },
    thread,
    time::{Duration, Instant},
};

/// At most one screen per frame reaches a window.
const FRAME: Duration = Duration::from_millis(16);
/// A program that ignores the hang up is killed after this.
const HANG_UP: Duration = Duration::from_secs(2);
/// Longer pastes are refused instead of being half delivered.
const MAX_PASTE: usize = 1024 * 1024;
/// Input waiting for a program that does not read it; more is dropped.
const PENDING_INPUT: usize = 64;
/// Events waiting for a window that does not read them; more disconnects it.
const PENDING_EVENTS: usize = 1024;
/// Work waiting for the state thread; output producers pause when it is full.
const PENDING_WORK: usize = 64;
/// How often the foreground programs are looked at, while a program is running.
const PROBE: Duration = Duration::from_millis(500);
/// How long after something was typed a shell can be told to be waiting.
const SETTLED: Duration = Duration::from_millis(300);
/// How long nothing may have been typed for the screen of an agent to be believed: what it
/// has not drawn yet would be submitted with the line. `PR00FVIEW_PROMPT_QUIET_MS` changes it.
const QUIET: Duration = Duration::from_secs(10);

enum Work {
    Connected(u64, Stream),
    Request(u64, Value),
    Gone(u64),
    Output(u64, Vec<u8>),
    Exited(u64, Option<i32>),
    /// An integrated agent, told apart by its serial, reported something.
    Agent(u64, Happened),
    AgentExited(u64, Option<i32>),
}

/// What waits to be written to one window. Only the newest screen is kept.
#[derive(Default)]
struct Outbox {
    events: VecDeque<Value>,
    screen: Option<Value>,
    closed: bool,
}

type Mailbox = Arc<(Mutex<Outbox>, Condvar)>;

struct Client {
    list: String,
    greeted: bool,
    stream: Stream,
    mail: Mailbox,
    shown: Option<u64>,
    size: (u16, u16),
    /// Its screen changed since the last one sent.
    stale: bool,
    /// A window shows the list; a program asking a question only greets it.
    window: bool,
    /// Capabilities of this particular window, absent in older greetings.
    confirm_worker: bool,
    command_kinds: bool,
    /// Its sessions keep a profile of their own.
    session_profiles: bool,
    command_args: bool,
    published: Instant,
}

impl Drop for Client {
    fn drop(&mut self) {
        self.mail
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .closed = true;
        self.mail.1.notify_one();
        let _ = self.stream.shutdown(Shutdown::Read);
    }
}

/// What may be in the prompt of a terminal, typed and not yet taken by a turn.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Draft {
    Unsent,
    /// Only what Pr00fview pasted: the user wrote nothing there.
    Left,
    /// The last thing typed was Enter.
    Submitted,
}

/// A terminal is named by the list it belongs to and its tab.
type Name = (String, u64);

struct Terminal {
    /// Tells its process apart from an earlier one of the same tab.
    serial: u64,
    leader: pty::Leader,
    /// The folder it was opened in.
    opened: PathBuf,
    state: TabState,
    emulator: Emulator,
    master: pty::Master,
    input: SyncSender<Vec<u8>>,
    /// Who was in front when the records were reported.
    reporter: Option<pty::Front>,
    /// The process of the agent `presence` speaks of.
    instance: Option<pty::Front>,
    /// Process that received the planning instruction, never inherited by a new agent.
    planning: Option<pty::Front>,
    /// What a change of planning made while it worked still has to write in its draft.
    planning_owed: Option<(pty::Front, &'static str)>,
    records: Records,
    /// What the windows were last told.
    presence: Option<Presence>,
    /// Where its shell was waiting, as they were last told.
    free: Option<PathBuf>,
    /// When something was last typed: a command takes a moment to start after it.
    typed: Instant,
    draft: Option<Draft>,
    /// Since when its agent has done what `presence` says.
    since: Instant,
    /// When its programs last printed something.
    printed: Instant,
    /// What the user wrote in the prompt, while every key since it was empty says so
    /// exactly: `None` once something else edited it.
    message: Option<String>,
    /// Something but Enter was typed at a question. It may have been typed after the answer,
    /// with the agent yet to report it, so until the next Enter it may be in the prompt.
    answering: bool,
    /// What was last typed ends in `\`, so an Enter only breaks the line.
    escaped: bool,
    /// A `\` was typed, which moving or erasing may leave right before the cursor.
    backslash: bool,
    /// An Enter may have sent nothing, so only a new turn takes it: an `@` may have opened
    /// a completion, or an edit may have left the cursor after a `\`.
    doubtful: bool,
    /// Input was dropped since its program last took some, and the windows were told.
    stalled: bool,
}

impl Terminal {
    /// Something was typed for its program. What answers a question stays out of the prompt.
    fn wrote(&mut self, draft: Draft) {
        let asked = self.presence.and_then(|p| p.activity) == Some(Activity::AwaitingReply);
        // Enter where nothing was typed sends nothing, so no turn would follow to clear it.
        let empty = draft == Draft::Submitted && self.draft.is_none() && !self.answering;
        self.answering = asked && draft == Draft::Unsent;
        if !asked && !empty {
            self.draft = Some(draft);
        }
    }

    /// Keeps [`Self::message`] up to date with a key press.
    fn follow_message(&mut self, press: &KeyPress) {
        // An answer to a question is not part of it.
        if self.presence.and_then(|p| p.activity) == Some(Activity::AwaitingReply) {
            return;
        }
        let modified = press.control || press.alt || press.platform;
        match press.key.as_str() {
            "enter" if !(modified || press.shift || self.escaped) => {
                self.message = Some(String::new());
            }
            "c" if press.control => self.message = Some(String::new()),
            "backspace" if !modified => {
                if let Some(message) = &mut self.message {
                    message.pop();
                }
            }
            _ => match press.text.as_ref().filter(|_| !modified) {
                Some(text) if !text.chars().any(char::is_control) => {
                    if let Some(message) = &mut self.message {
                        message.push_str(text);
                    }
                }
                _ => self.message = None,
            },
        }
    }

    /// Notes what was typed, for what a later Enter may do with it.
    fn typed_text(&mut self, text: &str) {
        self.escaped = text.ends_with('\\');
        self.backslash |= text.contains('\\');
        self.doubtful |= text.contains('@');
    }

    /// Where the shell waits for a command, once what was typed had time to start.
    fn waiting(&self) -> Option<PathBuf> {
        (self.typed.elapsed() >= SETTLED && pty::at_prompt(&self.master, &self.leader))
            .then(|| self.cwd())
            .flatten()
    }

    /// Whether a paste and Enter would send the paste alone. The screen of an agent whose
    /// prompt is known says so, however the keys went; of others, only what was typed does.
    fn prompt_free(&self, quiet: Duration) -> bool {
        let agent = self.presence.map(|p| p.agent);
        match agent.and_then(|agent| self.emulator.input_is_empty(agent)) {
            Some(empty) => {
                // One that printed nothing since may be stalled: it gets three times as long.
                let answered = self.printed >= self.typed;
                empty && self.typed.elapsed() >= if answered { quiet } else { quiet * 3 }
            }
            None => self.draft.is_none() && !self.answering,
        }
    }

    /// Whether a paste nobody asked for now would land in a prompt the user is not writing.
    /// Without this it goes in the middle of their message.
    fn unwritten(&self, quiet: Duration) -> bool {
        let agent = self.presence.map(|p| p.agent);
        (self.draft != Some(Draft::Unsent) && !self.answering)
            || agent.and_then(|a| self.emulator.input_is_empty(a)) == Some(true)
                && self.prompt_free(quiet)
    }

    /// What runs below its agent. Read when asked, sent to who asked and not kept.
    fn commands(&self, table: &pty::Table) -> agents::Commands {
        match self.front() {
            Some(front) => pty::commands(table, &self.master, &self.leader, front),
            None => agents::Commands::NoAgent,
        }
    }

    fn front(&self) -> Option<pty::Front> {
        (self.state == TabState::Live)
            .then(|| pty::front(&self.master, &self.leader))
            .flatten()
    }

    fn cwd(&self) -> Option<PathBuf> {
        (self.state == TabState::Live)
            .then(|| pty::cwd(&self.master))
            .flatten()
    }

    /// Forgets the reports of a program that is no longer in front, and names the one that is.
    fn look(&mut self) -> Option<Presence> {
        let front = self.front();
        if front != self.reporter {
            self.reporter = front;
            self.records.clear();
        }
        let found = front.and_then(|front| pty::agent(&self.master, &self.leader, front));
        self.instance = found.map(|(process, _)| process);
        Some(Presence {
            agent: found?.1,
            activity: self.records.activity(),
        })
    }
}

/// Plays what the user chose for `chime`, if anything, without holding up the service.
/// With no window there is nobody to tell that it failed.
fn ring(chime: Chime, role: Role) {
    thread::spawn(move || {
        let Ok(stored) = preferences::preference("sounds") else {
            return;
        };
        if let Some(path) = chime.sound(role, &stored) {
            let _ = LocalSounds.play(path);
        }
    });
}

mod commands;
mod integrated;
mod orchestration;
mod remembered;
#[cfg(all(test, unix))]
mod tests;

struct Service {
    env: Env,
    work: SyncSender<Work>,
    clients: HashMap<u64, Client>,
    terminals: HashMap<Name, Terminal>,
    /// The integrated agents, each in a tab that holds no terminal.
    agents: HashMap<Name, integrated::Integrated>,
    /// Sessions still running, and when to kill the ones that were hung up.
    processes: HashMap<u64, (pty::Leader, Option<Instant>)>,
    /// The tabs of the hung up sessions among `processes`.
    hung_up: HashMap<u64, Name>,
    /// Integrated agents whose processes may still run.
    agent_processes: Vec<(Name, Weak<dyn Any + Send + Sync>)>,
    /// Closed tabs whose windows are still to be told that nothing of them runs.
    awaited: Vec<Name>,
    serial: u64,
    idle_since: Instant,
    probed: Instant,
    spawned: Vec<orchestration::Spawned>,
    reports: Vec<orchestration::Report>,
    /// What orchestrators wrote to their workers and is yet to be submitted.
    messages: Vec<orchestration::Message>,
    /// Workers that were closed. A window that was not there to hear of it is told when it
    /// connects, or it would keep their rows.
    dismissed: Vec<Name>,
    commands: commands::Commands,
    /// [`QUIET`], or what the environment says.
    quiet: Duration,
    rewind_wait: Duration,
    /// A window asked for everything to end.
    quitting: bool,
    /// Integrated agents edit files without asking.
    accept_edits: bool,
}

/// How long the last words to the windows are given to leave.
const FAREWELL: Duration = Duration::from_millis(200);

/// Writes a window's mail until it is closed.
fn deliver(mut stream: Stream, mail: Mailbox) {
    loop {
        let message = {
            let mut outbox = mail.0.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                if let Some(event) = outbox.events.pop_front() {
                    break event;
                }
                if let Some(screen) = outbox.screen.take() {
                    break screen;
                }
                if outbox.closed {
                    let _ = stream.shutdown(Shutdown::Both);
                    return;
                }
                outbox = mail.1.wait(outbox).unwrap_or_else(PoisonError::into_inner);
            }
        };
        if wire::write_frame(&mut stream, &message).is_err() {
            let _ = stream.shutdown(Shutdown::Both);
            return;
        }
    }
}

fn accept(mut listener: Listener, work: SyncSender<Work>) {
    for client in 1.. {
        let Ok(stream) = listener.accept() else {
            // Such as no descriptors left, which lasts: trying at once would only spin.
            thread::sleep(Duration::from_millis(100));
            continue;
        };
        let (Ok(mut reader), work) = (stream.try_clone(), work.clone()) else {
            continue;
        };
        if work.send(Work::Connected(client, stream)).is_err() {
            return;
        }
        thread::spawn(move || {
            while let Ok(message) = wire::read_frame(&mut reader) {
                if work.send(Work::Request(client, message)).is_err() {
                    return;
                }
            }
            let _ = work.send(Work::Gone(client));
        });
    }
}

impl Service {
    fn connected(&mut self, id: u64, stream: Stream) {
        let mail = Mailbox::default();
        let Ok(writer) = stream.try_clone() else {
            return;
        };
        let delivering = mail.clone();
        thread::spawn(move || deliver(writer, delivering));
        self.clients.insert(
            id,
            Client {
                list: String::new(),
                greeted: false,
                stream,
                mail,
                shown: None,
                size: (80, 24),
                stale: false,
                window: false,
                confirm_worker: false,
                command_kinds: false,
                session_profiles: false,
                command_args: false,
                published: Instant::now() - FRAME,
            },
        );
    }

    fn post(&mut self, id: u64, event: Value) {
        let Some(client) = self.clients.get(&id) else {
            return;
        };
        let mut outbox = client.mail.0.lock().unwrap_or_else(PoisonError::into_inner);
        if outbox.events.len() >= PENDING_EVENTS {
            drop(outbox);
            // It stopped reading: without this its writer stays blocked for good.
            if let Some(stuck) = self.clients.remove(&id) {
                let _ = stuck.stream.shutdown(Shutdown::Both);
            }
            return;
        }
        outbox.events.push_back(event);
        drop(outbox);
        client.mail.1.notify_one();
    }

    fn send(&mut self, id: u64, update: &Update) {
        if let Some(event) = wire::encode_update(update) {
            self.post(id, event);
        }
    }

    /// Tells every window of `list`.
    fn announce(&mut self, list: &str, update: &Update) {
        let ids: Vec<u64> = self
            .clients
            .iter()
            .filter(|(_, c)| c.greeted && c.list == list)
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            self.send(id, update);
        }
    }

    /// The profile the window chose for a session. False when it could not be kept.
    fn choose_profile(&mut self, id: u64, name: &Name, profile: &str) -> bool {
        let profile = profile.trim();
        if let Err(error) = remembered::choose_session_profile(name, profile) {
            let why = format!("Cannot save the session's profile: {error}");
            self.send(id, &Update::Failed(Fault::Service(why)));
            return false;
        }
        let told = Update::SessionProfile(name.1, profile.to_owned());
        self.announce(&name.0, &told);
        true
    }

    /// A session being opened keeps its profile, or takes the default of now. A window
    /// from before profiles of sessions goes on following the default.
    fn keep_profile(&mut self, id: u64, name: &Name) {
        if !self.clients.get(&id).is_some_and(|c| c.session_profiles) {
            return;
        }
        match remembered::session_profile(name) {
            Ok(Some(kept)) => self.send(id, &Update::SessionProfile(name.1, kept)),
            Ok(None) => {
                if let Ok(default) = remembered::default_profile() {
                    self.choose_profile(id, name, &default);
                }
            }
            // Its spawns are refused until it can be read again.
            Err(_) => {}
        }
    }

    fn send_profiles(&mut self, id: u64, list: &str) {
        if !self.clients.get(&id).is_some_and(|c| c.session_profiles) {
            return;
        }
        for (tab, profile) in remembered::session_profiles(list) {
            self.send(id, &Update::SessionProfile(tab, profile));
        }
    }

    fn redraw(&mut self, name: &Name) {
        for client in self.clients.values_mut() {
            if client.list == name.0 && client.shown == Some(name.1) {
                client.stale = true;
            }
        }
    }

    fn request(&mut self, id: u64, message: &Value) {
        let Some(client) = self.clients.get_mut(&id) else {
            return;
        };
        if !client.greeted {
            // A window of another version is told ours and left to decide; nothing ends.
            match (message["hello"].as_u64(), message["list"].as_str()) {
                (Some(version), Some(list)) => {
                    client.greeted = version == wire::VERSION;
                    client.list = list.to_string();
                    client.confirm_worker = message["confirm_worker"] == true;
                    client.command_args = message["command_args"] == true;
                    client.command_kinds = message["command_kinds"] == true;
                    client.session_profiles = message["session_profiles"] == true;
                    self.post(id, wire::welcome());
                }
                _ => {
                    self.clients.remove(&id);
                }
            }
            return;
        }
        let list = client.list.clone();
        if let Some(question) = agents::decode_question(message, client.command_args) {
            let answer = self.answer(&list, question);
            self.post(id, answer);
            return;
        }
        let Some(command) = wire::decode_command(message) else {
            return;
        };
        let Some(client) = self.clients.get_mut(&id) else {
            return;
        };
        let shown = client.shown.map(|tab| (list.clone(), tab));
        let window = client.window;
        match command {
            // Only a client that said it is a window approves. Nothing checks that it is one:
            // any program of the user can say so, so this is not a sandbox.
            Command::Commands(action) if window => {
                let supports_args = client.command_args;
                if !supports_args
                    && matches!(
                        action,
                        CommandAction::ApproveWithArgs { .. }
                            | CommandAction::RunWithArgs { .. }
                            | CommandAction::AddWithArgs { .. }
                    )
                {
                    return;
                }
                let legacy =
                    !client.command_kinds && message.get("kind").is_none() && !supports_args;
                if let CommandAction::Approve { kind, .. }
                | CommandAction::ApproveWithArgs { kind, .. } = &action
                    && !legacy
                    && message["kind"] != kind.name()
                {
                    return;
                }
                self.command_action(action, legacy, supports_args, shown);
            }
            Command::Commands(_) => {}
            // Command lines may hold what only the user should read, as `status` gives an
            // orchestrator its own workers only.
            Command::Processes(tabs) if window => {
                let table = pty::Table::default();
                let found = tabs
                    .into_iter()
                    .filter_map(|tab| {
                        let terminal = self.terminals.get(&(list.clone(), tab))?;
                        Some((tab, terminal.commands(&table)))
                    })
                    .collect();
                if let Some(answer) = wire::encode_update(&Update::Processes(found)) {
                    self.post(id, answer);
                }
            }
            Command::Processes(_) => {}
            Command::Planning { tab, on } => {
                if window && client.shown == Some(tab) {
                    self.set_planning(id, &(list, tab), on);
                }
            }
            Command::Agent(action) if window => self.agent_action(id, &list, action),
            Command::Agent(_) => {}
            Command::SessionProfile { tab, profile } if window => {
                self.choose_profile(id, &(list, tab), &profile);
            }
            Command::SessionProfile { .. } => {}
            Command::Connect => {
                client.window = true;
                let records = self
                    .terminals
                    .iter()
                    .filter(|(name, _)| name.0 == list)
                    .map(|(name, t)| (name.1, t.state))
                    .chain(self.agent_records(&list))
                    .collect();
                self.send(id, &Update::Snapshot(records));
                let gone: Vec<u64> = self
                    .dismissed
                    .iter()
                    .filter(|name| name.0 == list)
                    .map(|name| name.1)
                    .collect();
                for tab in gone {
                    self.send(id, &Update::Dismiss(tab));
                }
                if message["ask"] == true {
                    self.choose_yolo(false);
                    self.choose_edits(false);
                } else {
                    self.restore_permissions();
                }
                self.send_commands(id);
                self.send_agents(id, &list);
                self.send_profiles(id, &list);
                // Nothing was looked at while no window was there.
                let names: Vec<Name> = self
                    .terminals
                    .keys()
                    .filter(|name| name.0 == list)
                    .cloned()
                    .collect();
                for name in names {
                    self.probe(&name);
                    if let Some(presence) = self.terminals.get(&name).and_then(|t| t.presence) {
                        self.send(id, &Update::Agent(name.1, Some(presence)));
                    }
                    if let Some(folder) = self.terminals.get(&name).and_then(|t| t.free.clone()) {
                        self.send(id, &Update::Free(name.1, Some(folder)));
                    }
                }
                self.send(id, &self.planning_tabs(&list));
            }
            Command::Launch { tab, cwd } => {
                let name = (list, tab);
                if !self.awaits_worker(&name.0, &cwd) {
                    self.keep_profile(id, &name);
                }
                self.launch(id, name, &cwd)
            }
            Command::Close { tab } => {
                let name = (list, tab);
                if self.agents.get(&name).is_some_and(|held| held.live()) {
                    self.note_silent(&name);
                }
                self.close_agent(&name);
                self.close(&name);
                remembered::forget_worker(&name);
                remembered::forget_session_profile(&name);
                self.awaited.push(name);
                self.tell_closed();
            }
            Command::Show(tab) => {
                client.shown = tab;
                client.stale = true;
                // Another terminal is a new picture, not the next frame of this one.
                client.published = Instant::now() - FRAME;
                if let Some(tab) = tab {
                    self.fit(id, &(list, tab));
                }
            }
            Command::Resize { columns, rows } => {
                client.size = (columns, rows);
                if let Some(name) = shown {
                    self.fit(id, &name);
                }
            }
            Command::Key(press) => {
                let asked = shown.as_ref().filter(|_| window && client.confirm_worker);
                if let Some(name) = asked.filter(|name| self.sends_to_worker(name, &press)) {
                    let text = self.terminals.get(name).and_then(|t| t.message.clone());
                    let update = Update::Confirm { tab: name.1, text };
                    self.send(id, &update);
                } else {
                    self.key(shown, &press);
                }
            }
            Command::Enter { tab } if window => {
                let enter = KeyPress {
                    key: "enter".into(),
                    ..KeyPress::default()
                };
                // The worker may now be asking for a permission or have left.
                let name = (list, tab);
                if self.sends_to_worker(&name, &enter) {
                    self.key(Some(name), &enter);
                } else {
                    let why = "The worker's prompt changed. Check it before sending again.";
                    self.send(id, &Update::Failed(Fault::Service(why.into())));
                }
            }
            Command::Enter { .. } => {}
            Command::Relay { tab, text } if window => {
                let name = (list, tab);
                self.probe(&name);
                match self.relay(&name, &text) {
                    Ok(()) => {
                        self.clear_draft(&name, &text);
                        self.send(id, &Update::Relayed(tab));
                    }
                    Err(why) => {
                        let why = match why {
                            Refusal::TooLong => "the message is longer than 16 KiB",
                            Refusal::NoAgent => "no agent is there",
                            _ => "it cannot take a message now",
                        };
                        let why = format!("Could not tell the orchestrator: {why}");
                        self.send(id, &Update::Failed(Fault::Service(why)));
                    }
                }
            }
            Command::Relay { .. } => {}
            Command::Paste(text) => self.paste(id, shown, &text),
            Command::Scroll(lines) => self.scroll(shown, lines),
            Command::Wheel { lines, at } => self.wheel(shown, lines, at),
            Command::Select(selecting) => {
                if let Some(name) = shown
                    && let Some(terminal) = self.terminals.get_mut(&name)
                {
                    terminal.emulator.select(selecting);
                    self.redraw(&name);
                }
            }
            Command::Mouse {
                button,
                action: action @ MouseAction::Move,
                at,
                alt,
                control,
            } => self.hover(shown, |emulator| {
                emulator.mouse_report(button, action, at, alt, control)
            }),
            Command::Mouse {
                button,
                action,
                at,
                alt,
                control,
            } => {
                let sent = self.input(shown.clone(), |terminal| {
                    terminal
                        .emulator
                        .mouse_report(button, action, at, alt, control)
                });
                if sent && let Some(terminal) = shown.and_then(|n| self.terminals.get_mut(&n)) {
                    // The program can move the insertion point without a key press.
                    terminal.message = None;
                    terminal.doubtful |= terminal.backslash;
                }
            }
            Command::Copy => {
                if let Some(text) = shown
                    .and_then(|name| self.terminals.get(&name))
                    .and_then(|t| t.emulator.selected_text())
                {
                    self.send(id, &Update::Copied(text));
                }
            }
            Command::Notes {
                id: asked,
                tab,
                text,
            } => {
                let name = (list, tab);
                // What the last look saw may be over.
                self.probe(&name);
                let left = if text.len() > MAX_MESSAGE {
                    Err(Refusal::TooLong)
                } else {
                    self.leave(&name, &clean(&text))
                };
                self.send(
                    id,
                    &Update::Notes(asked, left.map_err(Undelivered::Refused)),
                );
            }
            Command::Save(_) => {}
            // As with what it approves, only a window ends everything.
            Command::Shutdown if window => self.shut_down(),
            Command::Shutdown => {}
        }
    }

    /// Answers a program in one of the terminals of `list`.
    fn answer(&mut self, list: &str, question: agents::Question) -> Value {
        // What the last look saw may be over.
        let mut names: Vec<Name> = self
            .terminals
            .keys()
            .filter(|n| n.0 == list)
            .cloned()
            .collect();
        names.sort();
        for name in &names {
            self.probe(name);
        }
        match question {
            agents::Question::List { from } => {
                let terminals = names.iter().filter_map(|name| {
                    let terminal = self.terminals.get(name)?;
                    Some(agents::Peer {
                        tab: name.1,
                        presence: terminal.presence?,
                        folder: terminal.cwd(),
                    })
                });
                let integrated = self.integrated_peers(list);
                let mut peers: Vec<agents::Peer> = terminals.chain(integrated).collect();
                peers.retain(|peer| peer.tab != from);
                peers.sort_by_key(|peer| peer.tab);
                let mut reply = agents::encode_agents(peers.into_iter());
                if self.planning_on(&(list.to_owned(), from)) {
                    reply["planning"] = true.into();
                }
                reply
            }
            agents::Question::Tell { from, to, text } => {
                agents::encode_told(self.tell(list, from, to, &text))
            }
            agents::Question::Ready { from, task } => {
                agents::encode_refused("ready", self.ready_for(list, from, &task))
            }
            agents::Question::Spawn { from, folder, task } => {
                let done = self.spawn_worker(list, from, folder, &task);
                agents::encode_spawned(done.map(|()| self.others(list, from)))
            }
            agents::Question::Report { from, text } => {
                agents::encode_refused("reported", self.report(list, from, &text))
            }
            agents::Question::Command { from, ask } => self.ask_commands(list, from, ask),
            agents::Question::News { from } => agents::encode_news(&self.news(list, from)),
            agents::Question::Folders => agents::encode_folders(&self.folders()),
            agents::Question::Status { from, folder } => {
                agents::encode_status(self.status(list, from, folder.as_deref()))
            }
            agents::Question::Close { from, folder } => {
                agents::encode_closed(self.close_workers(list, from, folder.as_deref()))
            }
        }
    }

    /// Where there is a terminal, one is about to start, or a declared command is queued or
    /// running: of every list.
    fn folders(&self) -> Vec<PathBuf> {
        let open = self.terminals.values().flat_map(|t| {
            let shell = (t.state == TabState::Live)
                .then(|| pty::shell_cwd(&t.leader))
                .flatten();
            [Some(t.opened.clone()), t.cwd(), shell]
        });
        let open = open
            .flatten()
            .chain(self.awaited())
            .chain(self.agent_folders());
        open.chain(self.commands.folders()).collect()
    }

    /// Writes to another agent. The message is submitted by itself once that one can take
    /// it. One whose state is unknown never says when, unless it is a worker of `from` yet
    /// to report it: there the message is left unsent.
    fn tell(
        &mut self,
        list: &str,
        from: u64,
        to: u64,
        text: &str,
    ) -> Result<agents::Told, Refusal> {
        if from == to {
            return Err(Refusal::Yourself);
        }
        if text.len() > MAX_MESSAGE {
            return Err(Refusal::TooLong);
        }
        let (agent, cwd) = self
            .sender(&(list.to_owned(), from))
            .ok_or(Refusal::UnknownSender)?;
        let message = letter(agent, from, cwd.as_deref(), text);
        let to = (list.to_owned(), to);
        if let Some(held) = self.agents.get(&to).filter(|held| held.live()) {
            if !held.takes(&message) {
                return Err(Refusal::NotReady);
            }
            return Ok(match self.say_or_keep(&to, &message) {
                true => agents::Told::Submitted,
                false => agents::Told::Held,
            });
        }
        // Whose worker it is comes from what was recorded when it was spawned.
        let reports = self
            .terminals
            .get(&to)
            .and_then(|t| t.presence)
            .is_some_and(|p| p.activity.is_some());
        if reports || self.spawned_by(&to, from) {
            return self.hold(to, message);
        }
        if self
            .terminals
            .get(&to)
            .is_some_and(|t| !t.unwritten(self.quiet))
        {
            return Err(Refusal::NotReady);
        }
        self.leave(&to, &message).map(|()| agents::Told::Left)
    }

    /// Pastes `message` in the prompt of an agent that can take it, without sending it.
    fn leave(&mut self, name: &Name, message: &str) -> Result<(), Refusal> {
        let terminal = self.terminals.get_mut(name).ok_or(Refusal::NoAgent)?;
        let presence = terminal.presence.ok_or(Refusal::NoAgent)?;
        // Its question is for the user, and the text could answer it.
        if presence.activity == Some(Activity::AwaitingReply) {
            return Err(Refusal::AwaitingReply);
        }
        // Without it each line break is Enter.
        if !terminal.emulator.bracketed_paste() {
            return Err(Refusal::NotReady);
        }
        terminal
            .input
            .try_send(encode_paste(message, true))
            .map_err(|_| Refusal::NotReady)?;
        let untouched = terminal.draft != Some(Draft::Unsent);
        terminal.wrote(Draft::Unsent);
        if untouched && terminal.draft == Some(Draft::Unsent) {
            terminal.draft = Some(Draft::Left);
        }
        terminal.typed_text(message);
        terminal.typed = Instant::now();
        if terminal.emulator.follow_input() {
            self.redraw(name);
        }
        Ok(())
    }

    /// Gives the terminal the size of the window that shows it.
    fn fit(&mut self, id: u64, name: &Name) {
        let Some((columns, rows)) = self.clients.get(&id).map(|c| c.size) else {
            return;
        };
        if let Some(terminal) = self.terminals.get_mut(name) {
            terminal.emulator.resize(columns, rows);
            pty::resize(&terminal.master, columns, rows);
            self.redraw(name);
        }
    }

    fn start(&mut self, name: &Name, cwd: &Path, size: (u16, u16)) -> io::Result<Terminal> {
        let terminal = agents::terminal_value(&name.0, name.1);
        let pty::Pty { master, child } = pty::spawn(&self.env, &terminal, cwd, size.0, size.1)?;
        self.serial += 1;
        let serial = self.serial;
        let leader = pty::leader(&child);
        self.processes.insert(serial, (leader.clone(), None));
        let work = self.work.clone();
        thread::spawn(move || {
            let _ = work.send(Work::Exited(serial, pty::wait(child)));
        });
        let mut reader = pty::reader(&master)?;
        let work = self.work.clone();
        thread::spawn(move || {
            let mut buffer = [0; 16 * 1024];
            // Ends with an error once the last program closed the other side.
            while let Ok(read @ 1..) = reader.read(&mut buffer) {
                if work
                    .send(Work::Output(serial, buffer[..read].to_vec()))
                    .is_err()
                {
                    return;
                }
            }
        });
        let mut writer = pty::writer(&master)?;
        let (input, typed) = sync_channel::<Vec<u8>>(PENDING_INPUT);
        thread::spawn(move || {
            while let Ok(bytes) = typed.recv() {
                if writer.write_all(&bytes).is_err() {
                    return;
                }
            }
        });
        Ok(Terminal {
            serial,
            leader,
            opened: cwd.into(),
            state: TabState::Live,
            emulator: Emulator::new(size.0, size.1),
            master,
            input,
            reporter: None,
            instance: None,
            planning: None,
            planning_owed: None,
            records: Records::default(),
            presence: None,
            free: None,
            typed: Instant::now(),
            draft: None,
            message: Some(String::new()),
            since: Instant::now(),
            printed: Instant::now(),
            answering: false,
            escaped: false,
            backslash: false,
            doubtful: false,
            stalled: false,
        })
    }

    /// Looks at a terminal's foreground and tells its windows what changed.
    fn probe(&mut self, name: &Name) {
        let Some(terminal) = self.terminals.get_mut(name) else {
            return;
        };
        let presence = terminal.look();
        let reset = terminal.planning.is_some() && terminal.planning != terminal.instance;
        if reset {
            terminal.planning = None;
        }
        // Nothing is owed to an agent that left.
        let owed = terminal.planning_owed.map(|(instance, _)| instance);
        if owed.is_some() && owed != terminal.instance {
            terminal.planning_owed = None;
        }
        if presence != terminal.presence {
            let worth = chime(terminal.presence, presence);
            let activity = presence.and_then(|p| p.activity);
            let before = terminal.presence.and_then(|p| p.activity);
            let moved = activity != before;
            // A new turn takes what was submitted. One that only resumes after a question, or
            // starts by itself over an unsent draft, leaves the prompt as it was.
            // The end of a turn releases an Enter pressed during it: the agent may take what
            // it queued without starting another one.
            let began =
                activity == Some(Activity::Working) && before != Some(Activity::AwaitingReply);
            let ended = matches!(activity, Some(Activity::Done | Activity::Error))
                && matches!(before, Some(Activity::Working | Activity::AwaitingReply));
            if moved
                && (began || ended && !terminal.doubtful)
                && terminal.draft == Some(Draft::Submitted)
            {
                terminal.draft = None;
                terminal.backslash = false;
                terminal.doubtful = false;
            }
            // A question may be what took that Enter, pressed before the agent said it was
            // asking: the draft may still be in the prompt, so no end of turn releases it.
            if activity == Some(Activity::AwaitingReply) && terminal.draft == Some(Draft::Submitted)
            {
                terminal.draft = Some(Draft::Unsent);
            }
            if moved || presence.map(|p| p.agent) != terminal.presence.map(|p| p.agent) {
                terminal.since = Instant::now();
            }
            let old = std::mem::replace(&mut terminal.presence, presence);
            self.note_worker(name, old, presence);
            // A window on this list plays its own sounds.
            if !self.listened(&name.0)
                && let Some(worth) = worth
            {
                ring(worth, self.role(name));
            }
            self.announce(&name.0, &Update::Agent(name.1, presence));
        }
        if reset {
            self.announce(&name.0, &self.planning_tabs(&name.0));
        }
        self.tell_free(name);
    }

    /// Tells the windows when the shell of a terminal starts or stops waiting for a command.
    fn tell_free(&mut self, name: &Name) {
        let Some(terminal) = self.terminals.get_mut(name) else {
            return;
        };
        let free = terminal.waiting();
        if free != terminal.free {
            terminal.free.clone_from(&free);
            self.announce(&name.0, &Update::Free(name.1, free));
        }
    }

    fn listened(&self, list: &str) -> bool {
        self.clients.values().any(|c| c.greeted && c.list == list)
    }

    /// The running terminals: with no window on them, their sounds are still to be heard.
    fn watched(&self) -> impl Iterator<Item = &Name> {
        self.terminals
            .iter()
            .filter(|(_, t)| t.state == TabState::Live)
            .map(|(name, _)| name)
    }

    fn launch(&mut self, id: u64, name: Name, cwd: &Path) {
        // A tab asked for again is not the one that was dismissed.
        self.dismissed.retain(|gone| *gone != name);
        // Already running: never start a second process for a tab.
        if self
            .terminals
            .get(&name)
            .is_some_and(|t| t.state == TabState::Live)
        {
            self.send(id, &Update::State(name.1, TabState::Live));
            return;
        }
        // The tab is a terminal from here on, whether or not the shell starts.
        self.close_agent(&name);
        let size = self.clients.get(&id).map_or((80, 24), |c| c.size);
        let started = if cwd.is_dir() {
            self.start(&name, cwd, size)
                .map_err(|e| Fault::Service(e.to_string()))
        } else {
            Err(Fault::MissingFolder(cwd.into()))
        };
        match started {
            Ok(terminal) => {
                self.terminals.insert(name.clone(), terminal);
                // No screen yet: a blank one would make the prompt wait for the next frame.
                self.start_spawned(&name, cwd);
                self.announce(&name.0, &Update::State(name.1, TabState::Live));
            }
            Err(fault) => {
                self.fail_spawned(&name, cwd);
                self.send(id, &Update::Failed(fault));
                self.send(id, &Update::State(name.1, TabState::Interrupted));
            }
        }
    }

    /// Hangs up the terminal's session and forgets the terminal.
    fn close(&mut self, name: &Name) {
        let Some(terminal) = self.terminals.remove(name) else {
            return;
        };
        if terminal.planning.is_some() {
            self.announce(&name.0, &self.planning_tabs(&name.0));
        }
        if terminal.presence.is_some() {
            self.note_silent(name);
        }
        if let Some((leader, deadline)) = self.processes.get_mut(&terminal.serial) {
            pty::hang_up(leader);
            *deadline = Some(Instant::now() + HANG_UP);
            self.hung_up.insert(terminal.serial, name.clone());
        }
        self.redraw(name);
    }

    /// Queues `bytes` for the program of a terminal. False when they were dropped, which the
    /// windows are told once until it takes input again.
    fn queue_input(&mut self, name: &Name, bytes: Vec<u8>) -> bool {
        let Some(terminal) = self.terminals.get_mut(name) else {
            return false;
        };
        let sent = terminal.input.try_send(bytes).is_ok();
        let told = std::mem::replace(&mut terminal.stalled, !sent);
        if !sent && !told {
            let why = "Terminal input was dropped: its program is not taking it. Send it again.";
            let failed = Update::Failed(Fault::Service(why.into()));
            self.announce(&name.0, &failed);
        }
        sent
    }

    /// Sends what the user did to a terminal. False when nothing reached its queue: state that
    /// follows from the input must then stay as it was.
    fn input(
        &mut self,
        name: Option<Name>,
        bytes: impl FnOnce(&mut Terminal) -> Option<Vec<u8>>,
    ) -> bool {
        let Some(name) = name else {
            return false;
        };
        let Some(terminal) = self.terminals.get_mut(&name) else {
            return false;
        };
        if terminal.state != TabState::Live {
            return false;
        }
        let Some(bytes) = bytes(terminal) else {
            return false;
        };
        if !self.queue_input(&name, bytes) {
            return false;
        }
        let Some(terminal) = self.terminals.get_mut(&name) else {
            return false;
        };
        terminal.typed = Instant::now();
        // A command may be over before the next look, and is told as one all the same.
        if terminal.free.take().is_some() {
            self.announce(&name.0, &Update::Free(name.1, None));
        }
        if let Some(terminal) = self.terminals.get_mut(&name)
            // Sending an unchanged screen now would make the echo wait for the next frame.
            && terminal.emulator.follow_input()
        {
            self.redraw(&name);
        }
        true
    }

    /// The pointer passing over a program is not the user writing: the prompt, the history
    /// on screen and the selection stay as they are.
    fn hover(&mut self, name: Option<Name>, bytes: impl FnOnce(&Emulator) -> Option<Vec<u8>>) {
        if let Some(terminal) = name.and_then(|n| self.terminals.get_mut(&n))
            && terminal.state == TabState::Live
            && let Some(bytes) = bytes(&terminal.emulator)
        {
            // Dropped when the program is not reading: a later move says more.
            let _ = terminal.input.try_send(bytes);
        }
    }

    /// Whether `press` would send a message the user wrote to a worker's agent: not an
    /// answer to its question, and not an Enter on an empty prompt.
    fn sends_to_worker(&mut self, name: &Name, press: &KeyPress) -> bool {
        if press.key != "enter" || press.shift || press.alt || press.control {
            return false;
        }
        if self.orchestrator_of(name).is_none() {
            return false;
        }
        self.probe(name);
        let Some(terminal) = self.terminals.get(name) else {
            return false;
        };
        let Some(presence) = terminal.presence else {
            return false;
        };
        let shown_empty = terminal.printed >= terminal.typed
            && terminal.emulator.input_is_empty(presence.agent) == Some(true);
        presence.activity != Some(Activity::AwaitingReply)
            && !terminal.answering
            // A `\` before Enter only breaks the line.
            && !terminal.escaped
            && matches!(terminal.draft, Some(Draft::Unsent | Draft::Left))
            && !shown_empty
    }

    /// Takes back a message of one line that went another way.
    fn clear_draft(&mut self, name: &Name, text: &str) {
        let Some(terminal) = self.terminals.get(name) else {
            return;
        };
        if cfg!(windows)
            || text.contains(['\n', '\r'])
            || terminal.message.as_deref() != Some(text)
            || terminal.presence.and_then(|p| p.activity) == Some(Activity::AwaitingReply)
        {
            return;
        }
        let mut erased = true;
        for key in ["e", "u"] {
            let press = KeyPress {
                key: key.into(),
                control: true,
                ..KeyPress::default()
            };
            erased = erased
                && self.input(Some(name.clone()), |terminal| {
                    encode_key(&press, terminal.emulator.app_cursor())
                });
        }
        if erased && let Some(terminal) = self.terminals.get_mut(name) {
            terminal.draft = None;
            terminal.message = Some(String::new());
        }
    }

    /// Notes that the user wrote in the prompt of `name`.
    fn wrote(&mut self, name: Option<&Name>, draft: Draft) {
        if let Some(terminal) = name.and_then(|n| self.terminals.get_mut(n)) {
            terminal.wrote(draft);
        }
    }

    fn key(&mut self, name: Option<Name>, press: &KeyPress) {
        let sent = self.input(name.clone(), |terminal| {
            encode_key(press, terminal.emulator.app_cursor())
        });
        if !sent {
            return;
        }
        // With a modifier, Enter only breaks the line.
        let plain = !(press.shift || press.alt || press.control);
        if let Some(terminal) = name.as_ref().and_then(|n| self.terminals.get_mut(n)) {
            terminal.follow_message(press);
        }
        let draft = match press.key.as_str() {
            "enter" if plain => {
                let escaped = name.as_ref().and_then(|n| self.terminals.get(n));
                Some(match escaped.is_some_and(|t| t.escaped) {
                    true => Draft::Unsent,
                    false => Draft::Submitted,
                })
            }
            // These move or erase: they leave nothing in a prompt that was empty.
            "left" | "home" | "end" | "pageup" | "pagedown" | "down" | "backspace" | "delete" => {
                None
            }
            // Cycles the mode of an agent; a plain Tab may complete a command.
            "tab" if press.shift => None,
            _ => Some(Draft::Unsent),
        };
        // What moving or erasing leaves before the cursor cannot be seen from here.
        if draft.is_none()
            && let Some(terminal) = name.as_ref().and_then(|n| self.terminals.get_mut(n))
        {
            terminal.doubtful |= terminal.backslash;
        }
        if let Some(draft) = draft {
            self.wrote(name.as_ref(), draft);
            let text = press.text.as_deref().unwrap_or(&press.key);
            let text = if press.key == "enter" { "" } else { text };
            if let Some(terminal) = name.as_ref().and_then(|n| self.terminals.get_mut(n)) {
                terminal.typed_text(text);
            }
        }
    }

    fn paste(&mut self, id: u64, name: Option<Name>, text: &str) {
        if text.len() > MAX_PASTE {
            self.send(id, &Update::Failed(Fault::PasteTooLarge));
            return;
        }
        let sent = self.input(name.clone(), |terminal| {
            Some(encode_paste(text, terminal.emulator.bracketed_paste()))
        });
        if !sent {
            return;
        }
        self.wrote(name.as_ref(), Draft::Unsent);
        if let Some(terminal) = name.as_ref().and_then(|n| self.terminals.get_mut(n)) {
            terminal.typed_text(text);
            if let Some(message) = &mut terminal.message {
                message.push_str(&text.replace("\r\n", "\n").replace('\r', "\n"));
                if message.len() > MAX_MESSAGE {
                    terminal.message = None;
                }
            }
        }
    }

    fn scroll(&mut self, name: Option<Name>, lines: i32) {
        let Some(name) = name else {
            return;
        };
        if let Some(terminal) = self.terminals.get_mut(&name) {
            terminal.emulator.scroll(lines);
            self.redraw(&name);
        }
    }

    /// The wheel belongs to a program that captures the mouse or fills the screen.
    fn wheel(&mut self, name: Option<Name>, lines: i32, at: SelectPoint) {
        let Some(terminal) = name.as_ref().and_then(|n| self.terminals.get_mut(n)) else {
            return;
        };
        let steps = lines.unsigned_abs().min(10) as usize;
        let mut arrows = false;
        let bytes = if terminal.state != TabState::Live {
            None
        } else if let Some(report) = terminal.emulator.wheel_report(lines > 0, at) {
            Some(report.repeat(steps))
        } else if terminal.emulator.wheel_sends_arrows() {
            let press = KeyPress {
                key: if lines > 0 { "up" } else { "down" }.into(),
                ..KeyPress::default()
            };
            arrows = true;
            encode_key(&press, terminal.emulator.app_cursor()).map(|arrow| arrow.repeat(steps))
        } else {
            None
        };
        match bytes {
            Some(bytes) => {
                if let Some(name) = name
                    && self.queue_input(&name, bytes)
                    && let Some(terminal) = self.terminals.get_mut(&name)
                {
                    // Arrows may bring back an old prompt, though not downwards from an
                    // empty one.
                    if arrows && (lines > 0 || terminal.draft.is_some()) {
                        terminal.wrote(Draft::Unsent);
                    }
                    terminal.message = None;
                    terminal.typed = Instant::now();
                }
            }
            None => self.scroll(name, lines),
        }
    }

    fn name_of(&self, serial: u64) -> Option<Name> {
        self.terminals
            .iter()
            .find(|(_, t)| t.serial == serial)
            .map(|(name, _)| name.clone())
    }

    fn output(&mut self, serial: u64, bytes: &[u8]) {
        let Some(name) = self.name_of(serial) else {
            return;
        };
        let Some(terminal) = self.terminals.get_mut(&name) else {
            return;
        };
        terminal.printed = Instant::now();
        let reports = terminal.emulator.feed(bytes);
        let replies = terminal.emulator.take_replies();
        if !replies.is_empty() {
            self.queue_input(&name, replies);
        }
        let Some(terminal) = self.terminals.get_mut(&name) else {
            return;
        };
        let reported = !reports.is_empty();
        if reported {
            // Names whose reports these are before keeping them.
            terminal.look();
            for report in reports {
                terminal.records.apply(report);
            }
        }
        self.redraw(&name);
        if reported {
            self.probe(&name);
        }
    }

    fn exited(&mut self, serial: u64, code: Option<i32>) {
        // A closed terminal stays until its deadline: programs may outlive the shell.
        if self.processes.get(&serial).is_some_and(|p| p.1.is_none()) {
            self.processes.remove(&serial);
        }
        let Some(name) = self.name_of(serial) else {
            return;
        };
        if let Some(terminal) = self.terminals.get_mut(&name) {
            terminal.state = TabState::Ended(code);
            self.announce(&name.0, &Update::State(name.1, TabState::Ended(code)));
            self.probe(&name);
        }
    }

    /// Tells the windows of each closed tab once its processes ended or were killed.
    fn tell_closed(&mut self) {
        self.hung_up
            .retain(|serial, _| self.processes.contains_key(serial));
        self.agent_processes
            .retain(|(_, process)| process.strong_count() > 0);
        let (running, gone) = std::mem::take(&mut self.awaited)
            .into_iter()
            .partition(|name| {
                self.hung_up.values().any(|held| held == name)
                    || self.agent_processes.iter().any(|(held, _)| held == name)
            });
        self.awaited = running;
        for (list, tab) in Vec::<Name>::into_iter(gone) {
            self.announce(&list, &Update::Closed(tab));
        }
    }

    fn handle(&mut self, work: Work) {
        match work {
            Work::Connected(id, stream) => self.connected(id, stream),
            Work::Request(id, message) => self.request(id, &message),
            Work::Gone(id) => {
                self.clients.remove(&id);
            }
            Work::Output(serial, bytes) => self.output(serial, &bytes),
            Work::Exited(serial, code) => self.exited(serial, code),
            Work::Agent(serial, happened) => self.happened(serial, happened),
            Work::AgentExited(serial, code) => self.agent_exited(serial, code),
        }
        self.end_unseen_yolo();
    }

    fn tick(&mut self) {
        let now = Instant::now();
        if self.probed + PROBE <= now {
            self.probed = now;
            let names: Vec<Name> = self.watched().cloned().collect();
            for name in names {
                self.probe(&name);
            }
        }
        self.processes.retain(|_, (leader, deadline)| {
            let due = deadline.is_some_and(|at| at <= now);
            if due {
                pty::kill(leader);
            }
            !due
        });
        self.tell_closed();
        for terminal in self.terminals.values_mut() {
            if terminal
                .emulator
                .sync_deadline()
                .is_some_and(|at| at <= now)
            {
                terminal.emulator.end_sync();
            }
        }
        self.give_up_steers();
        self.give_up_rewinds();
        self.tell_reports();
        self.submit_messages();
        self.leave_planning();
        self.watch_commands();
        for client in self.clients.values_mut() {
            let Some(tab) = client.shown else {
                continue;
            };
            if !client.stale || client.published.elapsed() < FRAME {
                continue;
            }
            let name = (client.list.clone(), tab);
            if let Some(held) = self.agents.get(&name) {
                integrated::draw(client, tab, held);
                continue;
            }
            let Some(terminal) = self.terminals.get(&name) else {
                // Nothing to draw until it prints; a blank now would delay its prompt.
                client.stale = false;
                continue;
            };
            let mut outbox = client.mail.0.lock().unwrap_or_else(PoisonError::into_inner);
            // Drawn only once the previous one left, so a slow window gets no backlog.
            if outbox.screen.is_none() {
                let mut screen = terminal.emulator.screen();
                screen.cwd = terminal.cwd();
                let update = Update::Screen(tab, Arc::new(screen));
                outbox.screen = wire::encode_update(&update);
                client.stale = false;
                client.published = Instant::now();
                drop(outbox);
                client.mail.1.notify_one();
            }
        }
    }

    /// Ends all it holds; it leaves once their processes are gone, and only then do the
    /// windows see their connection close.
    fn shut_down(&mut self) {
        self.quitting = true;
        // Said first, so that no window takes it for a loss and brings the old one back.
        for id in self.clients.keys().copied().collect::<Vec<_>>() {
            self.send(id, &Update::ShutDown);
        }
        let agents: Vec<Name> = self.agents.keys().cloned().collect();
        for name in agents {
            self.close_agent(&name);
        }
        let terminals: Vec<Name> = self.terminals.keys().cloned().collect();
        for name in terminals {
            self.close(&name);
        }
        self.stop_commands();
    }

    fn busy(&self) -> bool {
        !self.clients.is_empty() && !self.quitting
            || !self.processes.is_empty()
            || self.commands.running()
            || self.agent_running()
            || acp::ending()
    }

    fn next_wake(&self, grace: Duration) -> Duration {
        let now = Instant::now();
        let kill = self.processes.values().filter_map(|p| p.1).min();
        let frame = self
            .clients
            .values()
            .filter(|c| c.stale && c.shown.is_some())
            .map(|c| (c.published + FRAME).max(now + FRAME / 4))
            .min();
        let sync = self
            .terminals
            .values()
            .filter_map(|t| t.emulator.sync_deadline())
            .min();
        let idle = (!self.busy()).then(|| self.idle_since + grace);
        let probe = self.watched().next().map(|_| self.probed + PROBE);
        // Nothing tells when the last group of an agent is gone, so it is looked at.
        let command = (self.commands.running() || acp::ending() || !self.awaited.is_empty())
            .then(|| now + commands::LOOK);
        [
            kill,
            frame,
            sync,
            idle,
            probe,
            command,
            self.next_unanswered(),
            self.next_unrewound(),
        ]
        .into_iter()
        .flatten()
        .min()
        .map_or(Duration::from_secs(60), |at| {
            at.saturating_duration_since(now)
        })
    }

    fn run(mut self, received: Receiver<Work>, grace: Duration) {
        loop {
            match received.recv_timeout(self.next_wake(grace)) {
                Ok(work) => self.handle(work),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            for work in received.try_iter().take(PENDING_WORK) {
                self.handle(work);
            }
            self.tick();
            if self.quitting && !self.busy() {
                // What was said to the windows is written by other threads.
                thread::sleep(FAREWELL);
                return;
            } else if self.busy() {
                self.idle_since = Instant::now();
            } else if self.idle_since.elapsed() >= grace {
                return;
            }
        }
    }
}

/// Serves until there has been no window and no running process for `grace`. Returns at
/// once when another service already serves this user.
pub fn serve(env: Env, grace: Duration) -> io::Result<()> {
    let Some((listener, serving)) = endpoint::listen(&env)? else {
        return Ok(());
    };
    let (work, received) = sync_channel(PENDING_WORK);
    let accepting = work.clone();
    thread::spawn(move || accept(listener, accepting));
    let quiet = env
        .get(std::ffi::OsStr::new("PR00FVIEW_PROMPT_QUIET_MS"))
        .and_then(|ms| ms.to_str()?.parse().ok())
        .map_or(QUIET, Duration::from_millis);
    // How long a rewind may go unanswered; tests shorten it.
    let rewind_wait = env
        .get(std::ffi::OsStr::new("PR00FVIEW_REWIND_WAIT_MS"))
        .and_then(|ms| ms.to_str()?.parse().ok())
        .map_or(integrated::REWIND_WAIT, Duration::from_millis);
    let service = Service {
        quiet,
        rewind_wait,
        env,
        work,
        clients: HashMap::new(),
        terminals: HashMap::new(),
        agents: HashMap::new(),
        processes: HashMap::new(),
        hung_up: HashMap::new(),
        agent_processes: Vec::new(),
        awaited: Vec::new(),
        serial: 0,
        idle_since: Instant::now(),
        probed: Instant::now(),
        spawned: Vec::new(),
        reports: Vec::new(),
        messages: Vec::new(),
        dismissed: Vec::new(),
        commands: commands::Commands::load(),
        quitting: false,
        accept_edits: false,
    };
    service.run(received, grace);
    serving.finish()
}
