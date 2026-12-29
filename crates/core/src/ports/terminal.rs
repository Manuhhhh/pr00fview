//! The terminal service: processes that outlive the window, and the screen of the visible one.
//! Calls never block; the answers arrive through [`TerminalHost::poll`].

use crate::domain::profile::Tuning;
use crate::domain::{
    agent::{Agent, Presence},
    commands::{Declaration, Kind, Limit},
    keys::KeyPress,
    screen::Screen,
    session::Conversation,
    terminal::{Sessions, TabState},
};
use std::{path::PathBuf, sync::Arc, time::Duration};

/// How a queued or running command is, at the moment it was told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub running: bool,
    pub elapsed: Duration,
    /// Processor time of it and of what it started, where the system tells it.
    pub cpu: Option<Duration>,
    /// It passed its limit. It goes on until somebody stops it.
    pub overdue: bool,
}

/// A declared command and what it is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandEntry {
    pub declaration: Declaration,
    pub run: Option<Progress>,
    /// What its last run printed.
    pub log: Option<PathBuf>,
    /// The tabs of the listening window that declared or ran it. `None` from a terminal
    /// service that records no use.
    pub tabs: Option<Vec<u64>>,
}

/// What the user does with the commands. Only a window may ask this.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandAction {
    /// Authorize just this pending request, without a reusable grant.
    ApproveOnce {
        id: u64,
        folder: PathBuf,
        command: String,
    },
    /// Yes to exactly what was shown; nothing when it changed since.
    Approve {
        folder: PathBuf,
        label: String,
        command: String,
        overrides: bool,
        kind: Kind,
    },
    /// A command the user wrote in a window: declared and approved at once.
    Add {
        folder: PathBuf,
        label: String,
        command: String,
        kind: Kind,
    },
    Run {
        folder: PathBuf,
        label: String,
    },
    /// Approval includes permission to append arbitrary literal arguments.
    ApproveWithArgs {
        folder: PathBuf,
        label: String,
        command: String,
        overrides: bool,
        kind: Kind,
    },
    /// A command the user wrote in a window: declared and approved at once.
    AddWithArgs {
        folder: PathBuf,
        label: String,
        command: String,
        kind: Kind,
    },
    RunWithArgs {
        command: String,
        args: Vec<String>,
        folder: PathBuf,
        label: String,
    },
    Stop(u64),
    Remove(u64),
    Limit(Limit),
    /// Takes every declared command as approved, until turned off or the last window is gone.
    Yolo(bool),
    /// Whether integrated agents edit files without asking.
    AcceptEdits(bool),
}

/// The list as it is stored between runs. It holds no input, output or environment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedList {
    pub sessions: Sessions,
    /// The session whose terminal was on screen.
    pub visible: Option<u64>,
    /// The user chose not to be asked before closing a terminal.
    pub close_without_asking: bool,
}

/// A mouse selection on the visible screen, in cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectPoint {
    pub column: u16,
    pub row: u16,
    /// The pointer is on the right half of the cell.
    pub right_half: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selecting {
    /// From here, by cell (1 click), word (2) or line (3).
    Start(SelectPoint, usize),
    Extend(SelectPoint),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseAction {
    Press,
    /// Moving with the button held.
    Drag,
    Release,
    /// Moving with no button held; the button of the report means nothing.
    Move,
}

/// The conversation a restored chat goes on with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resume {
    pub session: String,
    /// The tab was spawned by another agent: it gets no more than a worker does.
    pub worker: bool,
}

/// What the user does with the integrated agent of a tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentCommand {
    /// Start OpenCode (also supported by older services) in `cwd`. A user action only, like starting a shell.
    Start {
        tab: u64,
        cwd: PathBuf,
    },
    /// Start the chosen agent. Only an explicit send from the greeting includes
    /// a first prompt. It belongs to this launch and is never persisted.
    StartProfile {
        tab: u64,
        cwd: PathBuf,
        agent: Agent,
        first: Option<String>,
        /// The model and effort a profile asks for.
        tuning: Tuning,
        /// Continue a saved conversation: the tab comes back after its service is gone.
        resume: Option<Resume>,
        /// The profile the session has from now on, empty for none. `None` keeps the one
        /// it has, or takes the default of the moment.
        profile: Option<String>,
    },
    Prompt {
        tab: u64,
        text: String,
    },
    /// The user's answer to a permission the agent waits for.
    Answer {
        tab: u64,
        ask: u64,
        choice: String,
    },
    /// Replace the agent of an idle tab, keeping its program and folder: with other options,
    /// on a new conversation or continuing the one `resume` names. A user action only.
    Restart {
        tab: u64,
        options: crate::domain::session::Options,
        resume: Option<String>,
    },
    /// How its permissions are asked from now on, also during a turn.
    Mode {
        tab: u64,
        mode: String,
    },
    /// The user's answers to a question of the agent, one for each thing it asked.
    Reply {
        tab: u64,
        ask: u64,
        answers: Vec<String>,
    },
    /// Another model or effort for the conversation, also during a turn.
    Tune {
        tab: u64,
        model: Option<String>,
        effort: Option<String>,
    },
    /// Let the command that runs go on in the background.
    Background {
        tab: u64,
    },
    /// Stop the turn; the session goes on.
    Cancel {
        tab: u64,
    },
    /// Take back everything queued, to write it again.
    Reclaim {
        tab: u64,
    },
    /// Take the conversation back to before the prompt at `at` of its entries, forgetting
    /// that prompt and all that followed. Files are left as they are.
    Rewind {
        tab: u64,
        at: usize,
    },
    /// Take back the prompt queued at `at`, when it still reads `text`.
    Unqueue {
        tab: u64,
        at: usize,
        text: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Connect and report what the service holds.
    Connect,
    /// Start the user's shell for a tab. A user action only: nothing is ever started again.
    Launch {
        tab: u64,
        cwd: PathBuf,
    },
    /// End the process of a tab, if any, and drop its record.
    Close {
        tab: u64,
    },
    /// The tab on screen. Only its output is streamed.
    Show(Option<u64>),
    Resize {
        columns: u16,
        rows: u16,
    },
    Key(KeyPress),
    /// The Enter the user confirmed after [`Update::Confirm`], for the worker of `tab`.
    Enter {
        tab: u64,
    },
    /// Hands what the user wrote for the worker of `tab` to whoever spawned it.
    Relay {
        tab: u64,
        text: String,
    },
    Paste(String),
    /// Positive goes back into history.
    Scroll(i32),
    /// The mouse wheel over a cell: a program that captures the mouse receives it,
    /// otherwise it scrolls. Positive goes up.
    Wheel {
        lines: i32,
        at: SelectPoint,
    },
    Select(Selecting),
    /// A button over a cell, for a program that captures the mouse.
    Mouse {
        button: MouseButton,
        action: MouseAction,
        at: SelectPoint,
        alt: bool,
        control: bool,
    },
    Copy,
    Commands(CommandAction),
    /// Paste a standing planning instruction in the selected terminal agent's draft.
    Planning {
        tab: u64,
        on: bool,
    },
    /// What runs below the agents in these tabs. Answered with [`Update::Processes`], but by a
    /// service from before it was added, which says nothing. Only a window is answered.
    Processes(Vec<u64>),
    Agent(AgentCommand),
    /// The profile of the session in `tab` from now on, by name; empty for none. Its
    /// workers use it.
    SessionProfile {
        tab: u64,
        profile: String,
    },
    /// Leave the user's notes in the prompt of the agent in `tab`, on screen or not. Answered
    /// with the same `id`, but by a service from before it was added, which says nothing.
    Notes {
        id: u64,
        tab: u64,
        text: String,
    },
    Save(SavedList),
    /// End every terminal, agent and command of every window, and the service with them.
    /// Answered with [`Update::ShutDown`] once it is gone, or at once by one from before.
    Shutdown,
}

/// Why a text was not left in the prompt of an agent.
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

/// Why the notes of the user did not reach a prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Undelivered {
    Refused(Refusal),
    /// There is no connection to the service.
    Disconnected,
}

/// Why there is no terminal service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unavailable {
    /// The running service speaks another version of the protocol; holds that version.
    Incompatible(u64),
    /// Another Pr00fview window manages the list.
    Locked,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Link {
    /// Nothing has needed the service yet.
    Idle,
    Connected,
    /// Input is dropped meanwhile.
    Reconnecting,
    Unavailable(Unavailable),
}

/// A request that was not carried out. The window words it in its language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The folder of the session no longer exists.
    MissingFolder(PathBuf),
    PasteTooLarge,
    /// The running service cannot start the requested integrated agent.
    NoIntegratedAgents,
    /// The integrated agent of `tab` could not be run at all.
    AgentNotStarted {
        tab: u64,
        why: String,
    },
    /// What the service or the filesystem answered.
    Service(String),
}

#[derive(Clone, Debug)]
pub enum Update {
    Link(Link),
    /// All of the conversation of a tab, sent while it is on screen.
    Conversation(u64, Arc<Conversation>),
    /// The conversation that the chat of a tab would go on with after a restart of the
    /// service, sent also while it is off screen. `None` once it was cleared.
    Resumable(u64, Option<String>),
    /// Every record the service holds for the list; the rest was lost.
    Snapshot(Vec<(u64, TabState)>),
    State(u64, TabState),
    /// An agent asked for a terminal in `folder`: the window lists it, without showing it.
    Spawn {
        folder: PathBuf,
        name: String,
        /// The tab whose agent asked. A service from before it was added never says.
        spawner: Option<u64>,
        /// Set when the worker opens as an integrated chat of this agent.
        agent: Option<Agent>,
    },
    /// Enter was pressed on a message to the worker of `tab` and was held back until the
    /// user says what to do with it. `text` is the message, when all of it is known.
    Confirm {
        tab: u64,
        text: Option<String>,
    },
    /// The orchestrator of the worker of this tab got what was relayed.
    Relayed(u64),
    /// An agent closed the worker it had in this tab: the window drops it from its list.
    Dismiss(u64),
    Screen(u64, Arc<Screen>),
    /// The agent in a tab's foreground, sent when it changes, on screen or not.
    Agent(u64, Option<Presence>),
    /// The folder where a tab's shell waits for a command; `None` while something runs in it.
    /// A service from before it was added never sends it.
    Free(u64, Option<PathBuf>),
    /// The selected text, to be put on the clipboard.
    Copied(String),
    /// Every declared command, sent when something changes. A service from before it was
    /// added never says.
    Commands(Vec<CommandEntry>, Limit),
    /// Whether every declared command is taken as approved, sent to a window when it
    /// connects and on every change.
    Yolo(bool),
    AcceptEdits(bool),
    /// Terminal tabs with parallel planning on. Older services never send this.
    Planning(Vec<u64>),
    /// The profile the session in this tab has, empty for none. A session never told of
    /// follows the default. A service from before it was added never says.
    SessionProfile(u64, String),
    /// What runs below the agent of each tab asked about that still has a terminal.
    Processes(Vec<(u64, Processes)>),
    /// What became of the notes sent with this `id`.
    Notes(u64, Result<(), Undelivered>),
    Failed(Fault),
    /// The processes of the terminal or agent that `Command::Close` closed have ended or
    /// been killed. For a service from before it was added, the host says it after giving
    /// them time to.
    Closed(u64),
    ShutDown,
}

/// A process below the agent of a terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Process {
    /// How many listed processes are above it.
    pub depth: usize,
    /// Its command line, shortened.
    pub command: String,
    pub elapsed: Duration,
    /// Processor time of it and of what it started.
    pub cpu: Duration,
}

/// What runs below the agent of a terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Processes {
    /// This system does not let the service read them.
    Unavailable,
    /// No agent is in front of the terminal.
    NoAgent,
    Running {
        /// Each one followed by what it started.
        list: Vec<Process>,
        /// Left out as started together with the agent, such as MCP servers.
        helpers: usize,
        /// Left out past the most that are told.
        more: usize,
    },
}

pub trait TerminalHost {
    fn send(&self, command: Command);
    /// What happened since the last call. Screens are coalesced.
    fn poll(&self) -> Vec<Update>;
    /// Calls `wake`, from any thread, whenever `poll` has something new.
    fn on_update(&self, _wake: Wake) {}
}

pub type Wake = Box<dyn Fn() + Send>;
