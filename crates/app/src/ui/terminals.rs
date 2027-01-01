//! The terminals: the list the user owns, its keys and its actions. The processes live in
//! the terminal service; this controller outlives project changes, unlike the `Navigator`.
pub(in crate::ui) mod agent_view;
mod chat_asks;
mod chat_select;
mod chat_undo;
mod dock;
pub(in crate::ui) use dock::{Typed, footer_button, quoted, tool_button};
#[cfg(all(test, target_os = "linux"))]
pub(in crate::ui) use view::Role;
mod energy;
mod grid;
mod host;
mod links;
mod list;
mod overview;
pub(in crate::ui) use list::spinner;
pub(in crate::ui) use list::{ABOVE_WORKSPACES, activity_text};
#[cfg(all(test, target_os = "linux"))]
pub(in crate::ui) use overview::TaskRow;
mod screen;
mod task_popups;
pub(in crate::ui) use task_popups::TaskPopups;
pub(in crate::ui) mod to_worker;
mod view;

use super::ai::Starter;
use super::keys;
use super::windows;
use super::windows::WindowRef;
use super::*;
use gpui::ScrollHandle;
use pr00fview_core::domain::agent::AiFeature;
use pr00fview_core::domain::keymap::Command as Keys;
use pr00fview_core::domain::profile::Tuning;
use pr00fview_core::{
    domain::{
        agent::{Activity, Agent, Presence, most_urgent, working},
        keys::KeyPress,
        screen::Screen,
        terminal::{
            CloseAnswer, Closing, Session, Sessions, TabState, closing_tab, closing_terminal,
            needs_confirmation,
        },
    },
    ports::terminal::{AgentCommand, Command, Link, Resume, SavedList, TerminalHost},
};
use std::collections::HashMap;

const MIN_HEIGHT: f32 = 90.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum KeyTarget {
    Terminal,
    Filter,
    Rename,
    /// The name or the line of a command being written.
    Command,
    Arguments,
    /// The box for the next prompt of an integrated agent.
    Prompt,
    Elsewhere,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum TerminalKey {
    /// Input for the visible session: nothing else may see it.
    Send,
    Open,
    Commit,
    Cancel,
    Move(isize),
    /// Text for the focused input: the review shortcuts must not see it.
    Type,
    /// Send what is in the prompt.
    Submit,
    /// One more line in the prompt.
    Newline,
    /// Not the terminals' key.
    Pass,
}

pub(super) fn route_terminal_key(target: KeyTarget, key: &str, modified: bool) -> TerminalKey {
    match (target, key) {
        (KeyTarget::Elsewhere, _) => TerminalKey::Pass,
        (KeyTarget::Terminal, _) => TerminalKey::Send,
        (KeyTarget::Prompt, "enter") if !modified => TerminalKey::Submit,
        (KeyTarget::Prompt, "shift-enter") => TerminalKey::Newline,
        (KeyTarget::Prompt, _) => TerminalKey::Type,
        (_, "escape") if !modified => TerminalKey::Cancel,
        (KeyTarget::Filter, "enter") if !modified => TerminalKey::Open,
        (KeyTarget::Rename | KeyTarget::Command | KeyTarget::Arguments, "enter") if !modified => {
            TerminalKey::Commit
        }
        (KeyTarget::Filter, "up") if !modified => TerminalKey::Move(-1),
        (KeyTarget::Filter, "down") if !modified => TerminalKey::Move(1),
        _ => TerminalKey::Type,
    }
}

/// What the name input is editing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Renaming {
    Session(u64),
    Tab(u64),
}

/// The window's own chords for terminals: the program never receives them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Shortcut {
    /// One more tab in the selected terminal.
    Window,
    /// Another terminal.
    New,
    /// A chat with the orchestrator of the profile.
    Orchestrator,
    /// Another terminal with an agent in it.
    Agent,
    AgentTab,
    /// The tab on screen; the only one closes its terminal.
    Close,
    /// Name the selected tab.
    RenameTab,
    /// Name the selected terminal.
    RenameTerminal,
}

fn terminal_shortcut(stroke: &gpui::Keystroke, shown: bool) -> Option<Shortcut> {
    [
        (Keys::RenameTab, Shortcut::RenameTab),
        (Keys::RenameTerminal, Shortcut::RenameTerminal),
        (Keys::NewTerminal, Shortcut::New),
        (Keys::NewOrchestrator, Shortcut::Orchestrator),
        (Keys::NewAgent, Shortcut::Agent),
        (Keys::NewAgentTab, Shortcut::AgentTab),
        (Keys::NewTab, Shortcut::Window),
        (Keys::CloseWindow, Shortcut::Close),
    ]
    .into_iter()
    .find(|(command, shortcut)| {
        (shown || *shortcut != Shortcut::Close) && keys::pressed(*command, stroke)
    })
    .map(|(_, shortcut)| shortcut)
}

/// What a press on the terminal does besides typing: the clipboard chords.
#[derive(Clone, Debug, PartialEq, Eq)]
enum TerminalInput {
    Copy,
    Paste,
    Key(KeyPress),
    /// Nothing typed yet: a dead key waiting for the letter it accents.
    Ignore,
}

fn terminal_input(stroke: &gpui::Keystroke) -> TerminalInput {
    let m = &stroke.modifiers;
    if keys::pressed(Keys::TerminalCopy, stroke) {
        return TerminalInput::Copy;
    }
    if keys::pressed(Keys::TerminalPaste, stroke) {
        return TerminalInput::Paste;
    }
    // A printable key with no text is composing. GPUI names it after the US key in that
    // position, which must not be typed; the text arrives with the next press.
    if !m.control
        && !m.alt
        && !m.platform
        && stroke.key_char.is_none()
        && stroke.key.chars().count() == 1
    {
        return TerminalInput::Ignore;
    }
    TerminalInput::Key(KeyPress {
        key: stroke.key.clone(),
        text: stroke.key_char.clone(),
        control: m.control,
        alt: m.alt,
        shift: m.shift,
        platform: m.platform,
    })
}

pub(super) struct Terminals {
    pub(super) sessions: Sessions,
    pub(super) diff: terminal_diff::DiffPanel,
    pub(super) selected: Option<u64>,
    /// The panel with the terminals of every project.
    overview: overview::Overview,
    /// The terminal replaces the editor and the review panel.
    pub(super) shown: bool,
    /// The terminal is a panel under them; it counts only while not `shown`.
    pub(super) docked: bool,
    /// The tab the panel shows, whatever is chosen over it.
    pub(super) dock_tab: Option<u64>,
    pub(super) dock_height: f32,
    /// Pointer height and panel height when its border was grabbed.
    pub(super) dock_grab: Option<(f32, f32)>,
    /// The window has the desktop's focus.
    pub(super) window_active: bool,
    /// What had the keyboard before the terminal view opened.
    return_focus: Option<FocusHandle>,
    pub(super) focus: FocusHandle,
    pub(super) filter: Entity<Editor>,
    rename: Entity<Editor>,
    /// The category of the command being written; `None` while the form is closed.
    pub(super) command_form: Option<pr00fview_core::domain::commands::Kind>,
    pub(super) command_name: Entity<Editor>,
    pub(super) allow_args: bool,
    pub(super) args_for: Option<pr00fview_core::domain::commands::Declaration>,
    pub(super) command_args: Entity<Editor>,
    pub(super) command_line: Entity<Editor>,
    renaming: Option<Renaming>,
    /// Ends the naming when its input loses the focus.
    rename_left: Option<gpui::Subscription>,
    /// The list of agent profiles of the footer, while open.
    pub(super) profile_menu: Option<super::profiles::Menu>,
    /// The model and effort of the chat about to be launched.
    pub(super) preset: Tuning,
    /// The profile the next chat is started with.
    pub(super) preset_profile: Option<String>,
    /// The profile each tab has, as the service said; a tab not told follows the default.
    pub(super) session_profiles: HashMap<u64, String>,
    /// The Manage profiles view, while open.
    pub(super) manage: Option<super::profiles_view::Sheet>,
    /// The footer action whose list of ways is open.
    pub(super) actions_menu: Option<super::actions::Menu>,
    /// Where the button of the open list is: a press there closes it by itself.
    pub(super) actions_button: ScrollHandle,
    /// The declared commands, as the service last told them.
    pub(super) commands: Vec<pr00fview_core::ports::terminal::CommandEntry>,
    /// The list of declared commands is open above its button.
    pub(super) commands_open: bool,
    /// The service takes every declared command as approved.
    pub(super) yolo: bool,
    /// Integrated agents edit files without asking, as the service told.
    pub(super) edits: bool,
    pub(super) commands_button: ScrollHandle,
    /// Commands whose run ended a moment ago, by number: in which order, and how.
    pub(super) ended: HashMap<u64, (u64, crate::ui::commands::Mark)>,
    pub(super) ended_count: u64,
    /// What runs below the agent of each tab asked about, as the service last told it.
    pub(super) processes: HashMap<u64, pr00fview_core::ports::terminal::Processes>,
    /// A list of commands has arrived over this link.
    pub(super) commands_heard: bool,
    collapsed: bool,
    scroll: ScrollHandle,
    pub(super) height: f32,
    /// Pointer height and block height when the separator was grabbed.
    pub(super) grabbed: Option<(f32, f32)>,
    /// The block height as last laid out, which may be less than `height`.
    pub(super) block_height: std::rc::Rc<std::cell::Cell<f32>>,
    /// The user chose not to be asked before closing a terminal.
    pub(super) close_without_asking: bool,
    /// Absent in tests and until the window connects it.
    host: Option<Box<dyn TerminalHost>>,
    pub(super) link: Link,
    /// The last thing the service refused.
    pub(super) problem: Option<pr00fview_core::ports::terminal::Fault>,
    /// The screen of the visible tab.
    screen: Option<(u64, Arc<Screen>)>,
    /// The agent in each tab's foreground. Never stored: only the service knows it.
    pub(super) agents: HashMap<u64, Presence>,
    /// The folder of each tab whose shell waits for a command.
    pub(super) free: HashMap<u64, PathBuf>,
    /// The tab the service was last told is on screen.
    streaming: Option<u64>,
    pub(in crate::ui) saved: SavedList,
    /// Terminal to return to once the service says it still runs.
    restore: Option<u64>,
    /// The session whose «close this terminal?» is open.
    pub(super) closing: Option<u64>,
    /// The tabs that question is about; empty when it is about the whole session.
    pub(super) closing_tabs: Vec<u64>,
    /// The answer that Enter presses.
    pub(super) closing_choice: CloseAnswer,
    /// A message to a worker held back until the user says where it goes.
    pub(in crate::ui) to_worker: Option<to_worker::ToWorker>,
    surface: screen::Surface,
    pub(super) links: links::Links,
    pub(super) talks: agent_view::Talks,
}

impl Terminals {
    /// There is a terminal service to speak to.
    pub(super) fn served(&self) -> bool {
        self.host.is_some()
    }

    pub(super) fn new(cx: &mut Context<ReviewView>) -> Self {
        let filter = cx.new(Editor::search_input);
        cx.subscribe(&filter, |_, _, _: &editor::TextChanged, cx| cx.notify())
            .detach();
        let rename = cx.new(Editor::search_input);
        cx.subscribe(&rename, |_, _, _: &editor::TextChanged, cx| cx.notify())
            .detach();
        let [command_name, command_line, command_args] = [(); 3].map(|()| {
            let input = cx.new(Editor::search_input);
            cx.subscribe(&input, |_, _, _: &editor::TextChanged, cx| cx.notify())
                .detach();
            input
        });
        Self {
            command_form: None,
            command_name,
            command_line,
            allow_args: false,
            args_for: None,
            command_args,
            sessions: Sessions::default(),
            diff: Default::default(),
            selected: None,
            overview: Default::default(),
            shown: false,
            docked: false,
            dock_tab: None,
            dock_height: zf(260.),
            dock_grab: None,
            window_active: false,
            return_focus: None,
            focus: cx.focus_handle(),
            filter,
            rename,
            renaming: None,
            rename_left: None,
            actions_menu: None,
            profile_menu: None,
            preset: Tuning::default(),
            preset_profile: None,
            session_profiles: HashMap::new(),
            manage: None,
            actions_button: ScrollHandle::new(),
            commands: Vec::new(),
            commands_open: false,
            yolo: false,
            edits: false,
            commands_button: ScrollHandle::new(),
            ended: HashMap::new(),
            ended_count: 0,
            processes: HashMap::new(),
            commands_heard: false,
            collapsed: false,
            scroll: ScrollHandle::new(),
            height: zf(220.),
            grabbed: None,
            block_height: Default::default(),
            close_without_asking: false,
            host: None,
            link: Link::Idle,
            problem: None,
            screen: None,
            agents: HashMap::new(),
            free: HashMap::new(),
            streaming: None,
            saved: SavedList::default(),
            restore: None,
            closing: None,
            closing_tabs: Vec::new(),
            closing_choice: CloseAnswer::Cancel,
            to_worker: None,
            surface: Default::default(),
            links: Default::default(),
            talks: Default::default(),
        }
    }

    /// A shell is on screen, in the whole view or in the panel.
    pub(super) fn visible(&self) -> bool {
        self.shown || self.docked
    }

    fn query<'a>(&self, cx: &'a App) -> &'a str {
        self.filter.read(cx).text()
    }

    /// Whether the keys are going into a program, the list filter or a new name.
    pub(super) fn typing(&self, window: &Window, cx: &App) -> bool {
        self.target(window, cx) != KeyTarget::Elsewhere
    }

    fn target(&self, window: &Window, cx: &App) -> KeyTarget {
        if self.visible() && self.focus.is_focused(window) {
            KeyTarget::Terminal
        } else if self.filter.focus_handle(cx).is_focused(window) {
            KeyTarget::Filter
        } else if self.rename.focus_handle(cx).is_focused(window) {
            KeyTarget::Rename
        } else if self.command_args.focus_handle(cx).is_focused(window) {
            KeyTarget::Arguments
        } else if [&self.command_name, &self.command_line]
            .iter()
            .any(|input| input.focus_handle(cx).is_focused(window))
        {
            KeyTarget::Command
        } else {
            KeyTarget::Elsewhere
        }
    }

    pub(super) fn captures(&self, window: &Window, cx: &App) -> bool {
        self.target(window, cx) != KeyTarget::Elsewhere
    }

    pub(super) fn drag_to(&mut self, y: f32, window_height: f32) {
        if let Some((from, height)) = self.grabbed {
            self.height = (height + from - y).clamp(
                zf(MIN_HEIGHT),
                (window_height - zf(200.)).max(zf(MIN_HEIGHT)),
            );
        }
    }

    /// The tab of the selected session.
    pub(in crate::ui) fn current_tab(&self) -> Option<pr00fview_core::domain::terminal::Tab> {
        if self.docked && !self.shown {
            return self.dock_tab.and_then(|tab| self.sessions.tab(tab));
        }
        self.selected
            .and_then(|id| self.sessions.get(id))
            .map(|s| s.active_tab())
    }

    /// The terminal that holds `tab`.
    pub(super) fn session_of(&self, tab: u64) -> Option<u64> {
        let all = self.sessions.all().iter();
        all.filter(|s| s.tabs.iter().any(|t| t.id == tab))
            .map(|s| s.id)
            .next()
    }

    /// The tabs of the top bar, each with its session: those of the selected terminal, of
    /// its orchestrator and of its workers.
    pub(super) fn bar_tabs(&self) -> Vec<(u64, u64)> {
        let family = self.selected.map(|id| self.sessions.family(id));
        let sessions = family
            .iter()
            .flatten()
            .filter_map(|&id| self.sessions.get(id));
        sessions
            .flat_map(|s| s.tabs.iter().map(|t| (s.id, t.id)))
            .collect()
    }

    /// The user is looking at `tab`, so there is nothing to call them for.
    pub(super) fn on_screen(&self, tab: u64) -> bool {
        self.window_active && self.visible() && self.current_tab().is_some_and(|t| t.id == tab)
    }

    /// The agent that speaks for a session: its most urgent tab, the shown one among equals.
    pub(super) fn session_agent(&self, session: &Session) -> Option<Presence> {
        let shown = session.active_tab().id;
        let others = session.tabs.iter().map(|t| t.id).filter(|id| *id != shown);
        most_urgent(
            std::iter::once(shown)
                .chain(others)
                .filter_map(|id| self.agent(id)),
        )
    }

    /// How many of a session's tabs have an agent working.
    pub(super) fn session_working(&self, session: &Session) -> usize {
        working(session.tabs.iter().filter_map(|t| self.agent(t.id)))
    }

    /// Input reaches a process only over a live connection to a running tab. An integrated
    /// agent takes no keys.
    pub(in crate::ui) fn writable(&self) -> bool {
        self.link == Link::Connected
            && self
                .current_tab()
                .is_some_and(|t| t.state == TabState::Live && !self.sessions.is_integrated(t.id))
    }

    /// The agent in the foreground of `tab`.
    pub(in crate::ui) fn agent(&self, tab: u64) -> Option<Presence> {
        // With AI off no agent is pointed out, though its program runs on.
        let shown = super::ai::enabled(AiFeature::Agents);
        self.agents.get(&tab).copied().filter(|_| shown)
    }

    pub(in crate::ui) fn command(&self, command: Command) {
        if let Some(host) = &self.host {
            host.send(command);
        }
    }
}

impl ReviewView {
    /// A new session starts in the open project, or in the home folder without one.
    pub(in crate::ui) fn new_session_folder(&self) -> PathBuf {
        self.root
            .clone()
            .or_else(home)
            .unwrap_or_else(|| PathBuf::from("/"))
    }

    /// Asks for the tab's shell, or its integrated agent, in the session's folder.
    pub(super) fn launch(&mut self, session: u64, tab: u64) {
        if let Some(cwd) = self.terminals.sessions.get(session).map(|s| s.cwd.clone()) {
            self.launch_in(tab, cwd, None);
        }
    }

    fn launch_in(&mut self, tab: u64, cwd: PathBuf, first: Option<String>) {
        self.terminals.problem = None;
        // With AI agents off, no agent is started: the tab gets a shell.
        if !super::ai::enabled(AiFeature::Agents) {
            self.terminals.sessions.set_shell(tab);
        }
        self.terminals.sessions.set_state(tab, TabState::Starting);
        let tuning = std::mem::take(&mut self.terminals.preset);
        let profile = self.terminals.preset_profile.take();
        self.terminals
            .command(match self.terminals.sessions.integrated_agent(tab) {
                // Older services understand this form for OpenCode only.
                Some(Agent::OpenCode)
                    if first.is_none()
                        && tuning.is_default()
                        && profile.is_none()
                        && self.terminals.sessions.resumable(tab).is_none() =>
                {
                    Command::Agent(AgentCommand::Start { tab, cwd })
                }
                Some(agent) => Command::Agent(AgentCommand::StartProfile {
                    tab,
                    cwd,
                    agent,
                    first,
                    tuning,
                    resume: self
                        .terminals
                        .sessions
                        .resumable(tab)
                        .map(|session| Resume {
                            session: session.into(),
                            worker: self.terminals.sessions.is_worker(tab),
                        }),
                    profile,
                }),
                None => Command::Launch { tab, cwd },
            });
    }

    pub(super) fn bar_tabs(&self) -> Vec<(u64, u64)> {
        self.terminals.bar_tabs()
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn add_terminal(&mut self, cx: &mut Context<Self>) -> u64 {
        self.add_terminal_with(super::ai::default_agent(), cx)
    }

    fn add_terminal_with(&mut self, starter: Option<Starter>, cx: &mut Context<Self>) -> u64 {
        let id = self.add_session(&self.new_session_folder(), starter, cx);
        self.start_agent(starter);
        id
    }

    /// Types the agent in the session just made, once it is the one shown. An integrated one
    /// started with the session.
    pub(super) fn start_agent(&self, starter: Option<Starter>) {
        if let Some(Starter::Terminal(agent)) = starter {
            self.type_line(dock::Typed {
                line: agent.command().into(),
                reused: false,
            });
        }
    }

    /// A new shell session on screen.
    pub(super) fn add_terminal_in(&mut self, folder: &Path, cx: &mut Context<Self>) -> u64 {
        self.add_session(folder, None, cx)
    }

    /// A new session on screen, for `starter` to open in it.
    pub(super) fn add_session(
        &mut self,
        folder: &Path,
        starter: Option<Starter>,
        cx: &mut Context<Self>,
    ) -> u64 {
        let id = self.create_terminal(folder, starter, None, cx);
        self.show_terminal(id, cx);
        self.reveal_terminal(cx);
        id
    }

    /// A new session with its shell, or its integrated agent, not yet on screen.
    pub(super) fn create_terminal(
        &mut self,
        folder: &Path,
        starter: Option<Starter>,
        first: Option<String>,
        cx: &mut Context<Self>,
    ) -> u64 {
        let id = self.list_terminal(folder, cx);
        if let Some(tab) = self.terminals.sessions.get(id).map(|s| s.active_tab().id) {
            if let Some(Starter::Integrated(agent)) = starter {
                self.terminals.sessions.set_integrated_agent(tab, agent);
            }
            self.launch_in(tab, folder.to_owned(), first);
        }
        id
    }

    /// A new session in the list, its shell still to be launched.
    fn list_terminal(&mut self, folder: &Path, cx: &mut Context<Self>) -> u64 {
        let id = self.terminals.sessions.create(folder);
        // A filter that hides the new row is dropped.
        if !self
            .terminals
            .sessions
            .matching(self.terminals.query(cx))
            .any(|s| s.id == id)
        {
            self.terminals
                .filter
                .update(cx, |input, cx| input.clear_query(cx));
        }
        self.terminals.collapsed = false;
        if self.tasks_listed() {
            self.place_terminals(cx);
        }
        id
    }

    /// Shows one session. The editor, its draft and the layout stay as they are, and
    /// nothing is launched.
    pub(super) fn show_terminal(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.terminals.sessions.get(id).is_none() {
            return;
        }
        self.chat_leave_file();
        self.terminals.selected = Some(id);
        self.terminals.shown = true;
        self.terminals.restore = None;
        // Choosing a terminal tries again after a failed connection.
        if matches!(self.terminals.link, Link::Unavailable(_)) {
            self.terminals.command(Command::Connect);
        }
        self.follow_terminal_diff(cx);
        // One made since they were last read, by an agent perhaps, is named too.
        self.load_trees(cx);
        self.sync_terminals();
        cx.notify();
    }

    pub(super) fn open_terminal(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.terminals.shown {
            self.terminals.return_focus = window.focused(cx);
        }
        self.show_terminal(id, cx);
        window.focus(&self.terminals.focus, cx);
        // In a narrow window the sidebar covers the terminal.
        if window.viewport_size().width < zpx(620.) {
            self.nav.close_panel();
        }
    }

    /// Back to the code, for a file opened from the sidebar or the picker.
    pub(super) fn leave_terminal(&mut self, cx: &mut Context<Self>) {
        self.terminals.restore = None;
        if std::mem::take(&mut self.terminals.shown) {
            self.refocus = true;
            self.sync_terminals();
            self.recheck_disk(cx);
            self.reload_git(cx);
            cx.notify();
        }
    }

    /// A new shell, shown with the keyboard.
    pub(super) fn new_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.new_session_with(super::ai::default_agent(), window, cx);
    }

    /// The default agent; without one, Claude in its terminal, as the box of the chat.
    pub(super) fn new_agent_starter(&self) -> Starter {
        super::ai::default_agent().unwrap_or(Starter::Terminal(Agent::ClaudeCode))
    }

    /// A new session with `starter` in it, shown with the keyboard.
    pub(super) fn new_session_with(
        &mut self,
        starter: Option<Starter>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.terminals.shown {
            self.terminals.return_focus = window.focused(cx);
        }
        let id = self.add_terminal_with(starter, cx);
        self.open_terminal(id, window, cx);
    }

    /// One more tab of the session on screen, with `starter` in it.
    pub(super) fn new_tab(
        &mut self,
        starter: Option<Starter>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(session) = self.terminals.selected {
            self.open_terminal(session, window, cx);
            self.open_tab_with(starter, window, cx);
        }
    }

    /// One more shell in the selected terminal, or a first terminal without any.
    pub(super) fn new_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.terminals.selected;
        match selected.filter(|&id| self.terminals.sessions.get(id).is_some()) {
            Some(id) => {
                self.open_terminal(id, window, cx);
                self.open_tab(window, cx);
            }
            None => self.new_terminal(window, cx),
        }
    }

    pub(super) fn back_to_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.terminals.shown = false;
        self.reload_git(cx);
        match self.terminals.return_focus.take() {
            Some(focus) => window.focus(&focus, cx),
            None => window.focus(&self.focus, cx),
        }
        self.sync_terminals();
        self.recheck_disk(cx);
        cx.notify();
    }

    fn reveal_terminal(&self, cx: &App) {
        let query = self.terminals.query(cx);
        let selected = self.terminals.selected;
        let rows = self.terminals.sessions.shown_rows(query, selected);
        if let Some(row) = rows.iter().position(|(s, _)| Some(s.id) == selected) {
            self.terminals.scroll.scroll_to_item(row);
        }
    }

    fn rename_terminal(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(name) = self.terminals.sessions.get(id).map(|s| s.name.clone()) {
            self.edit_name(Renaming::Session(id), &name, window, cx);
        }
    }

    fn selected_terminal(&self) -> Option<(u64, &Session)> {
        let id = self.terminals.selected?;
        Some((id, self.terminals.sessions.get(id)?))
    }

    /// Edits the name of a tab of the selected terminal, whose view carries the input.
    pub(super) fn name_tab(&mut self, tab: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(session) = self.terminals.selected
            && !self.terminals.shown
        {
            self.open_terminal(session, window, cx);
        }
        self.select_tab(tab, window, cx);
        self.rename_tab(tab, window, cx);
    }

    /// Opens the side bar where the rows of the sessions are: the list goes under any panel,
    /// and without it only their own panel has them.
    pub(super) fn show_session_rows(&mut self) {
        self.nav.ensure_panel();
        if !super::settings::sessions_view().has_list() {
            self.nav.show_terminals();
        }
    }

    /// Edits the name of a terminal in the list, bringing its row into sight.
    pub(super) fn name_terminal(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.show_session_rows();
        self.terminals.collapsed = false;
        let query = self.terminals.query(cx);
        if !self.terminals.sessions.matching(query).any(|s| s.id == id) {
            self.terminals
                .filter
                .update(cx, |input, cx| input.clear_query(cx));
        }
        self.reveal_terminal(cx);
        self.rename_terminal(id, window, cx);
    }

    /// Takes a terminal to the end of the list, or to its start.
    pub(super) fn move_terminal(&mut self, id: u64, to_end: bool, cx: &mut Context<Self>) {
        if self.terminals.sessions.move_session(id, to_end) {
            self.sync_terminals();
            cx.notify();
        }
    }

    pub(super) fn rename_tab(&mut self, tab: u64, window: &mut Window, cx: &mut Context<Self>) {
        let owner = self.terminals.session_of(tab);
        if let Some(session) = owner.and_then(|id| self.terminals.sessions.get(id)) {
            let name = session.tab_name(tab).unwrap_or_default().to_string();
            self.edit_name(Renaming::Tab(tab), &name, window, cx);
        }
    }

    fn edit_name(
        &mut self,
        what: Renaming,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.terminals.renaming = Some(what);
        self.terminals.rename.update(cx, |input, cx| {
            input.clear_query(cx);
            input.type_text(name, cx);
        });
        let input = self.terminals.rename.focus_handle(cx);
        window.focus(&input, cx);
        let left = cx.on_blur(&input, window, |v, _, cx| v.finish_rename(cx));
        self.terminals.rename_left = Some(left);
        cx.notify();
    }

    /// The name input was left, by a press or a focus change elsewhere: as Enter does.
    /// Nothing happens once Enter or Escape ended the naming.
    pub(super) fn finish_rename(&mut self, cx: &mut Context<Self>) {
        if self.terminals.renaming.is_some() {
            let name = self.terminals.rename.read(cx).text().to_string();
            self.commit_rename(&name);
            cx.notify();
        }
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn type_in_name(&mut self, text: &str, cx: &mut Context<Self>) {
        self.terminals
            .rename
            .update(cx, |input, cx| input.type_text(text, cx));
    }

    fn commit_rename(&mut self, name: &str) {
        match self.terminals.renaming.take() {
            Some(Renaming::Session(id)) => self.terminals.sessions.rename(id, name),
            Some(Renaming::Tab(tab)) => self.terminals.sessions.rename_tab(tab, name),
            None => return,
        };
        self.sync_terminals();
    }

    /// The visible terminal takes the keyboard back; otherwise the review does.
    pub(in crate::ui) fn focus_after_list_input(&self, window: &mut Window, cx: &mut App) {
        window.focus(
            if self.terminals.shown {
                &self.terminals.focus
            } else {
                &self.focus
            },
            cx,
        );
    }

    fn open_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_tab_with(None, window, cx);
    }

    pub(super) fn open_tab_with(
        &mut self,
        starter: Option<Starter>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.terminals.selected
            && let Some(tab) = self.terminals.sessions.open_tab(id)
        {
            if let Some(Starter::Integrated(agent)) = starter {
                self.terminals.sessions.set_integrated_agent(tab, agent);
            }
            self.launch(id, tab);
            self.sync_terminals();
            self.start_agent(starter);
            window.focus(&self.terminals.focus, cx);
            cx.notify();
        }
    }

    pub(super) fn select_tab(&mut self, tab: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.terminals.selected.is_some() {
            self.select_tab_of(tab, cx);
            window.focus(&self.terminals.focus, cx);
        }
    }

    /// Shows a tab of the bar. One of another session of the family selects that session,
    /// so the header, the panels and the diff follow its folder.
    pub(super) fn select_tab_of(&mut self, tab: u64, cx: &mut Context<Self>) {
        let Some(id) = self.terminals.session_of(tab) else {
            return;
        };
        let changed = self.terminals.selected != Some(id);
        self.terminals.sessions.select_tab(id, tab);
        self.terminals.selected = Some(id);
        if changed && self.terminals.shown {
            self.show_terminal(id, cx);
            self.reveal_terminal(cx);
        }
        if let Some(place) = self.bar_tabs().iter().position(|&(_, t)| t == tab) {
            self.windows.tabs_scroll.scroll_to_item(place);
        }
        self.sync_terminals();
        cx.notify();
    }

    /// What a chord does to the tabs of the selected terminal. False without one.
    pub(super) fn tab_chord(
        &mut self,
        chord: windows::Chord,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use windows::Chord;
        let selected = self.terminals.selected;
        let Some((id, session)) =
            selected.and_then(|id| Some((id, self.terminals.sessions.get(id)?)))
        else {
            return false;
        };
        let active = session.active_tab().id;
        let bar = self.bar_tabs();
        let current = bar.iter().position(|&(_, t)| t == active).unwrap_or(0);
        let Some(place) = windows::target_place(chord, current, bar.len()) else {
            return true;
        };
        match chord {
            Chord::Pick(_) | Chord::Step(_) => {
                let tab = bar[place].1;
                if !self.terminals.shown {
                    self.open_terminal(id, window, cx);
                }
                self.select_tab(tab, window, cx);
            }
            Chord::Swap(_) | Chord::Move(_) => {
                // A tab keeps its session: it only trades places with the others of it.
                let (owner, other) = bar[place];
                let own = |s: &Session| s.tabs.iter().position(|t| t.id == other);
                let inside = self.terminals.sessions.get(id).and_then(own);
                if owner == id
                    && let Some(inside) = inside
                    && self.terminals.sessions.swap_tab(id, active, inside)
                {
                    self.windows.tabs_scroll.scroll_to_item(place);
                    self.sync_terminals();
                    cx.notify();
                }
            }
        }
        true
    }

    /// Puts the dragged tab where the tab `onto` is.
    pub(super) fn drop_tab_window(&mut self, dragged: u64, onto: u64, cx: &mut Context<Self>) {
        // Its own session, which on a bar with workers may not be the one shown.
        let Some(id) = self.terminals.session_of(dragged) else {
            return;
        };
        let Some(session) = self.terminals.sessions.get(id) else {
            return;
        };
        let place = |tab| session.tabs.iter().position(|t| t.id == tab);
        let (Some(from), Some(to)) = (place(dragged), place(onto)) else {
            return;
        };
        for place in windows::drag_steps(from, to) {
            self.terminals.sessions.swap_tab(id, dragged, place);
        }
        self.sync_terminals();
        cx.notify();
    }

    /// The × of a tab. Closing one of several is immediate unless its agent is in progress;
    /// closing the only one closes the terminal, which asks.
    pub(super) fn close_tab(&mut self, tab: u64, cx: &mut Context<Self>) {
        if self.pinned(&WindowRef::Tab(tab)) {
            return;
        }
        let Some(id) = self.terminals.session_of(tab) else {
            return;
        };
        let Some(tabs) = self.terminals.sessions.get(id).map(|s| s.tabs.len()) else {
            return;
        };
        let skip = self.terminals.close_without_asking;
        let busy = self.busy(tab);
        match closing_tab(tabs, skip, busy) {
            _ if tabs == 1 => self.request_close_terminal(id, cx),
            Closing::Ask => self.ask_close(id, vec![tab], cx),
            Closing::Tab | Closing::Terminal => self.drop_tab(id, tab, cx),
        }
    }

    /// Ends one tab of several.
    fn drop_tab(&mut self, id: u64, tab: u64, cx: &mut Context<Self>) {
        let state = self.terminals.sessions.tab(tab).map(|t| t.state);
        if state.is_some_and(needs_confirmation) && self.cannot_end() {
            return;
        }
        if self.terminals.sessions.close_tab(id, tab) {
            self.terminals.command(Command::Close { tab });
            self.sync_terminals();
            cx.notify();
        }
    }

    /// Whether closing `tab` would interrupt an agent.
    fn busy(&self, tab: u64) -> bool {
        self.terminals
            .agents
            .get(&tab)
            .is_some_and(|a| a.in_progress())
    }

    pub(super) fn ask_close(&mut self, id: u64, tabs: Vec<u64>, cx: &mut Context<Self>) {
        self.terminals.closing = Some(id);
        self.terminals.closing_tabs = tabs;
        self.terminals.closing_choice = CloseAnswer::Cancel;
        cx.notify();
    }

    /// Closes several tabs of the selected terminal, asking once for all the busy ones.
    pub(super) fn close_tabs(&mut self, tabs: Vec<u64>, cx: &mut Context<Self>) {
        let (busy, idle): (Vec<u64>, Vec<u64>) = tabs.into_iter().partition(|t| self.busy(*t));
        for tab in idle {
            self.close_tab(tab, cx);
        }
        let busy: Vec<u64> = busy
            .into_iter()
            .filter(|t| !self.pinned(&WindowRef::Tab(*t)))
            .collect();
        let owner = busy.first().and_then(|&t| self.terminals.session_of(t));
        if let Some(id) = owner
            && !busy.is_empty()
            && !self.cannot_end()
        {
            self.ask_close(id, busy, cx);
        }
    }

    /// Whether an agent is in progress in any tab of `id`.
    pub(super) fn session_busy(&self, id: u64) -> bool {
        let session = self.terminals.sessions.get(id);
        session.is_some_and(|s| s.tabs.iter().any(|t| self.busy(t.id)))
    }

    /// The workers that closing the terminal `id` closes with it, theirs included. A pinned
    /// one stays, as any pinned window does.
    fn closing_workers(&self, id: u64) -> Vec<u64> {
        let sessions = &self.terminals.sessions;
        let mut workers = sessions.workers(id);
        workers.retain(|&worker| {
            sessions
                .get(worker)
                .is_some_and(|s| !s.tabs.iter().any(|t| self.pinned(&WindowRef::Tab(t.id))))
        });
        workers
    }

    /// How many workers closing `id` takes, and how many of them are working. `None` when
    /// it takes none.
    pub(super) fn workers_warning(&self, id: u64) -> Option<(usize, usize)> {
        let workers = self.closing_workers(id);
        let working = workers.iter().filter(|&&w| self.session_busy(w)).count();
        (!workers.is_empty()).then_some((workers.len(), working))
    }

    /// The answers the open question offers: one about an agent or about workers cannot be
    /// silenced.
    pub(super) fn close_answers(&self) -> &'static [CloseAnswer] {
        let always = !self.terminals.closing_tabs.is_empty()
            || self
                .terminals
                .closing
                .is_some_and(|id| self.session_busy(id) || self.workers_warning(id).is_some());
        if always {
            &[CloseAnswer::Cancel, CloseAnswer::Accept]
        } else {
            &[
                CloseAnswer::Accept,
                CloseAnswer::DontAskAgain,
                CloseAnswer::Cancel,
            ]
        }
    }

    /// Where the chosen answer is now: the ones offered change when an agent stops or starts.
    /// One that is not offered any more gives way to «Cancel».
    pub(super) fn close_place(&self) -> usize {
        let answers = self.close_answers();
        let chosen = self.terminals.closing_choice;
        let place = answers.iter().position(|answer| *answer == chosen);
        place.unwrap_or_else(|| {
            let cancel = answers.iter().position(|a| *a == CloseAnswer::Cancel);
            cancel.unwrap_or_default()
        })
    }

    /// Without a connection a process could not be ended.
    pub(super) fn cannot_end(&self) -> bool {
        self.terminals.host.is_some() && self.terminals.link != Link::Connected
    }

    /// The × of a terminal: asks, unless the user chose not to be asked and no agent is
    /// in progress.
    pub(super) fn request_close_terminal(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(session) = self.terminals.sessions.get(id) else {
            return;
        };
        if session
            .tabs
            .iter()
            .any(|t| self.pinned(&WindowRef::Tab(t.id)))
        {
            return;
        }
        let workers = self.closing_workers(id);
        let mut closing = std::iter::once(&id)
            .chain(&workers)
            .filter_map(|&id| self.terminals.sessions.get(id))
            .flat_map(|s| &s.tabs);
        if closing.any(|t| needs_confirmation(t.state)) && self.cannot_end() {
            return;
        }
        let busy = self.session_busy(id);
        let skip = self.terminals.close_without_asking;
        if !workers.is_empty() || closing_terminal(skip, busy) == Closing::Ask {
            self.ask_close(id, Vec::new(), cx);
        } else {
            self.close_terminal(id, cx);
        }
    }

    /// The confirmed close of a whole terminal, with its workers. Their worktrees and
    /// branches are kept.
    fn close_with_workers(&mut self, id: u64, cx: &mut Context<Self>) {
        let workers = self.closing_workers(id);
        // The one on screen gives way to a neighbor of the orchestrator, chosen below.
        if self
            .terminals
            .selected
            .is_some_and(|s| workers.contains(&s))
        {
            self.terminals.selected = Some(id);
        }
        for worker in workers {
            for tab in self.terminals.sessions.remove(worker) {
                self.terminals.command(Command::Close { tab });
            }
        }
        self.close_terminal(id, cx);
    }

    /// An answer of the modal.
    pub(super) fn answer_close(&mut self, answer: CloseAnswer, cx: &mut Context<Self>) {
        let Some(id) = self.terminals.closing.take() else {
            return;
        };
        let tabs = std::mem::take(&mut self.terminals.closing_tabs);
        self.terminals.close_without_asking |= answer.remembers();
        if answer.closes() {
            if tabs.is_empty() {
                self.close_with_workers(id, cx);
            } else {
                for tab in tabs {
                    // The last one left takes the workspace with it.
                    if self.terminals.sessions.get(id).map(|s| s.tabs.len()) == Some(1) {
                        // Workers were not part of this question: ask about them.
                        if self.workers_warning(id).is_some() {
                            self.ask_close(id, Vec::new(), cx);
                            break;
                        }
                        self.close_terminal(id, cx);
                    } else {
                        self.drop_tab(id, tab, cx);
                    }
                }
            }
        }
        cx.notify();
    }

    /// Ends every process of the session and drops its row. A neighbor takes its place on
    /// screen, or the code when none remains.
    pub(super) fn close_terminal(&mut self, id: u64, cx: &mut Context<Self>) {
        let successor = self.terminals.sessions.successor(id);
        for tab in self.terminals.sessions.remove(id) {
            self.terminals.command(Command::Close { tab });
        }
        self.drop_closed_diffs();
        if self.terminals.selected == Some(id) {
            self.terminals.selected = successor;
            if self.terminals.shown {
                match successor {
                    Some(next) => self.show_terminal(next, cx),
                    None => self.leave_terminal(cx),
                }
            }
        }
        self.sync_terminals();
        cx.notify();
    }

    /// A new shell for a tab whose process ended or was lost. No command is repeated.
    pub(super) fn restart_tab(&mut self, tab: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.terminals.selected {
            self.launch(id, tab);
            self.terminals.screen = None;
            self.sync_terminals();
            window.focus(&self.terminals.focus, cx);
            cx.notify();
        }
    }

    /// Returns true when the key was the terminals' and nothing else may act on it.
    pub(super) fn terminal_key(
        &mut self,
        event: &gpui::KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let key = &event.keystroke;
        let in_front = self.terminals.shown
            || (self.terminals.docked && self.terminals.focus.is_focused(window));
        match terminal_shortcut(key, in_front) {
            Some(Shortcut::Window) => {
                self.new_window(window, cx);
                return Some(true);
            }
            Some(Shortcut::New) => {
                self.new_terminal(window, cx);
                return Some(true);
            }
            Some(Shortcut::Orchestrator) => {
                self.open_orchestrator(window, cx);
                return Some(true);
            }
            // With AI agents off the chord is not taken.
            Some(action @ (Shortcut::Agent | Shortcut::AgentTab)) => {
                if super::ai::enabled(AiFeature::Agents) {
                    let profile = self.profile_in_use();
                    let session = self
                        .selected_terminal()
                        .filter(|_| action == Shortcut::AgentTab)
                        .map(|(id, _)| id);
                    if !profile.is_empty() {
                        self.open_profile_agent(profile, session, window, cx);
                    } else if session.is_some() {
                        self.new_tab(Some(self.new_agent_starter()), window, cx);
                    } else {
                        self.new_session_with(Some(self.new_agent_starter()), window, cx);
                    }
                    return Some(true);
                }
            }
            Some(Shortcut::Close) => {
                // In the panel it is the tab the panel shows that closes.
                if !self.terminals.shown
                    && let Some(tab) = self.terminals.dock_tab
                    && let Some(id) = self.terminals.session_of(tab)
                {
                    self.terminals.selected = Some(id);
                    self.terminals.sessions.select_tab(id, tab);
                }
                let tab = self
                    .terminals
                    .selected
                    .and_then(|id| self.terminals.sessions.get(id))
                    .map(|s| s.active_tab().id);
                if let Some(tab) = tab {
                    self.close_tab(tab, cx);
                }
                return Some(true);
            }
            // Without a terminal the chord is not taken.
            Some(Shortcut::RenameTab) => {
                if let Some(tab) = self
                    .selected_terminal()
                    .map(|(_, session)| session.active_tab().id)
                {
                    self.name_tab(tab, window, cx);
                    return Some(true);
                }
            }
            Some(Shortcut::RenameTerminal) => {
                if let Some(id) = self.selected_terminal().map(|(id, _)| id) {
                    self.name_terminal(id, window, cx);
                    return Some(true);
                }
            }
            None => {}
        }
        let target = self.terminals.target(window, cx);
        let plain = !key.modifiers.modified() && !key.modifiers.shift;
        if self.prompting(window, cx) && self.chat_shortcut(key, cx) {
            return Some(true);
        }
        if self.turning(window, cx) && self.chat_search(key, cx) {
            return Some(true);
        }
        if plain && self.turning(window, cx) && self.menu_key(&key.key, cx) {
            return Some(true);
        }
        let held = &key.modifiers;
        let chord = held.control && !held.shift && !held.alt && !held.platform;
        if chord && self.prompting(window, cx) {
            match key.key.as_str() {
                "up" if self.chat_edit_queue(cx) => return Some(true),
                "enter" => {
                    self.send_now(cx);
                    return Some(true);
                }
                _ => {}
            }
        }
        let leaves = key.key == "b" && key.modifiers.control && !key.modifiers.shift;
        if leaves && self.prompting(window, cx) && self.chat_background(cx) {
            return Some(true);
        }
        let copies = keys::pressed(Keys::Copy, key) || keys::pressed(Keys::TerminalCopy, key);
        if copies && self.prompting(window, cx) && self.chat_copy(cx) {
            return Some(true);
        }
        if keys::pressed(Keys::Paste, key) && self.prompting(window, cx) && self.chat_paste(cx) {
            return Some(true);
        }
        let target = match target {
            KeyTarget::Elsewhere if self.prompting(window, cx) => KeyTarget::Prompt,
            target => target,
        };
        let held = &key.modifiers;
        let only_shift = held.shift && !held.control && !held.alt && !held.platform;
        let pressed = match only_shift && key.key == "enter" {
            true => "shift-enter",
            false => &key.key,
        };
        match route_terminal_key(target, pressed, held.modified()) {
            TerminalKey::Submit => self.send_prompt(cx),
            TerminalKey::Newline => self.prompt_newline(cx),
            TerminalKey::Pass => return None,
            TerminalKey::Type => return Some(false),
            TerminalKey::Send => {
                let writable = self.terminals.writable();
                let input = terminal_input(key);
                // Text selected in the diff takes Ctrl+C, or what copies, once: it is copied, not sent, so it
                // cannot interrupt the program. Any other key drops that selection.
                let copies = matches!(input, TerminalInput::Copy) || keys::pressed(Keys::Copy, key);
                let selected = self.terminals.diff.selected_text();
                if self.terminals.diff.has_selection() {
                    self.terminals.diff.clear_selection();
                    cx.notify();
                }
                if copies && let Some(text) = selected {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                    return Some(true);
                }
                match input {
                    TerminalInput::Copy => self.terminals.command(Command::Copy),
                    TerminalInput::Paste => {
                        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text())
                            && writable
                        {
                            self.terminals.command(Command::Paste(text));
                        }
                    }
                    TerminalInput::Ignore => {}
                    TerminalInput::Key(press) => {
                        if writable {
                            self.terminals.command(Command::Key(press));
                        }
                    }
                }
            }
            TerminalKey::Move(step) => {
                let query = self.terminals.query(cx);
                self.terminals.selected =
                    self.terminals
                        .sessions
                        .neighbor(query, self.terminals.selected, step);
                if self.terminals.shown
                    && let Some(id) = self.terminals.selected
                {
                    self.show_terminal(id, cx);
                }
                self.reveal_terminal(cx);
            }
            TerminalKey::Open => {
                // The selection counts only while the filter shows it.
                let query = self.terminals.query(cx);
                if let Some(id) =
                    self.terminals
                        .sessions
                        .neighbor(query, self.terminals.selected, 0)
                {
                    self.open_terminal(id, window, cx);
                }
            }
            TerminalKey::Commit if target == KeyTarget::Arguments => {
                if self.submit_args(cx) {
                    self.focus_after_list_input(window, cx);
                }
            }
            TerminalKey::Commit if target == KeyTarget::Command => {
                if self.add_written_command(cx) {
                    self.focus_after_list_input(window, cx);
                }
            }
            TerminalKey::Commit => {
                let name = self.terminals.rename.read(cx).text().to_string();
                self.commit_rename(&name);
                self.focus_after_list_input(window, cx);
            }
            TerminalKey::Cancel => {
                if target == KeyTarget::Filter {
                    self.terminals
                        .filter
                        .update(cx, |input, cx| input.clear_query(cx));
                }
                if target == KeyTarget::Arguments {
                    self.terminals.args_for = None;
                } else if target == KeyTarget::Command {
                    self.terminals.command_form = None;
                }
                self.terminals.renaming = None;
                self.focus_after_list_input(window, cx);
            }
        }
        cx.notify();
        Some(true)
    }
}

#[cfg(test)]
mod tests;
