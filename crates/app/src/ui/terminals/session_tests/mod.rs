//! The window against a fake terminal service: what it asks for, and what it never does.
use super::*;
use crate::ui::{ModalKey, terminals::to_worker::Answer};
use crate::ui::{ai::Starter, new_terminal::Plus};
use crate::ui::{
    navigation::{Field, Panel},
    windows::WindowRef,
};
use pr00fview_core::domain::commands::{Declaration, Kind, Limit, Outcome};
use pr00fview_core::{
    domain::session::{Ask, Choice, Conversation, Entry, Phase, ToolState},
    domain::{
        agent::{Activity, Agent, Presence},
        screen::{Run, Screen, Style},
        terminal::{CloseAnswer, Sessions, TabState},
    },
    ports::terminal::{
        AgentCommand, Command, CommandAction, CommandEntry, Fault, Link, Process, Processes,
        Progress, Resume, SavedList, TerminalHost, Update,
    },
};
use std::sync::Mutex;

mod agents_in_progress;
mod attention;
mod blocking_switches;
mod chat_history;
mod chat_messages;
mod closing_tabs;
mod command_buttons;
mod command_terminals;
mod diffs_and_links;
mod failing_worktrees;
mod integrated_tabs;
mod nested_workers;
mod overview_panel;
mod reopening;
mod restored_chats;
mod reusable_commands;
mod session_starts;
mod side_panel;
mod sounds_heard;
mod tab_keys;
mod tab_marks;
mod task_batches;
mod worker_bars;
mod worker_chats;

#[derive(Clone, Default)]
struct FakeHost {
    sent: Arc<Mutex<Vec<Command>>>,
    waiting: Arc<Mutex<Vec<Update>>>,
}

impl TerminalHost for FakeHost {
    fn send(&self, command: Command) {
        self.sent.lock().unwrap().push(command);
    }

    fn poll(&self) -> Vec<Update> {
        std::mem::take(&mut self.waiting.lock().unwrap())
    }
}

impl FakeHost {
    fn answer(&self, updates: impl IntoIterator<Item = Update>) {
        self.waiting.lock().unwrap().extend(updates);
    }

    /// What was asked since the last call, without the saves.
    fn asked(&self) -> Vec<Command> {
        std::mem::take(&mut *self.sent.lock().unwrap())
            .into_iter()
            .filter(|c| !matches!(c, Command::Save(_) | Command::Resize { .. }))
            .collect()
    }
}

/// Runs `script` on a window without a project.
fn with_view(script: impl FnOnce(&mut ReviewView, &mut Context<ReviewView>) + 'static) {
    gpui_platform::headless().run(move |cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        view.update(cx, script);
        stop_after(cx, 50, |_| {});
    });
}

/// Two stored sessions whose shells ran; the second one was on screen.
fn stored() -> (SavedList, [(u64, u64); 2]) {
    let mut sessions = Sessions::default();
    let ids = ["/w/api", "/w/web"].map(|folder| {
        let id = sessions.create(Path::new(folder));
        let tab = sessions.get(id).unwrap().active_tab().id;
        sessions.set_state(tab, TabState::Live);
        (id, tab)
    });
    let list = SavedList {
        sessions,
        visible: Some(ids[1].0),
        close_without_asking: false,
    };
    (list, ids)
}

/// The stored list with a Claude Code chat in the first tab and `abc` as its conversation.
fn stored_chat() -> (SavedList, [(u64, u64); 2]) {
    let (mut list, ids) = stored();
    list.sessions
        .set_integrated_agent(ids[0].1, Agent::ClaudeCode);
    list.sessions.set_conversation(ids[0].1, Some("abc".into()));
    list.visible = Some(ids[0].0);
    (list, ids)
}

/// Records what it was asked to play.
#[derive(Default)]
struct FakeSounds(Mutex<Vec<std::path::PathBuf>>);

impl pr00fview_core::ports::sound::Sounds for FakeSounds {
    fn play(&self, path: &Path) -> io::Result<()> {
        self.0.lock().unwrap().push(path.to_owned());
        Ok(())
    }
}

/// The two stored workspaces over a live connection, the second one on screen.
fn connected(v: &mut ReviewView, cx: &mut Context<ReviewView>) -> (FakeHost, [(u64, u64); 2]) {
    let host = FakeHost::default();
    let (list, ids) = stored();
    v.adopt_terminals(list, Box::new(host.clone()), cx);
    host.answer([
        Update::Link(Link::Connected),
        Update::Snapshot(vec![(ids[0].1, TabState::Live), (ids[1].1, TabState::Live)]),
    ]);
    v.poll_terminals(cx);
    host.asked();
    (host, ids)
}

/// A new running tab of `session` whose agent says `activity`.
fn agent_tab(
    v: &mut ReviewView,
    host: &FakeHost,
    session: u64,
    activity: Activity,
    cx: &mut Context<ReviewView>,
) -> u64 {
    let tab = v.terminals.sessions.open_tab(session).unwrap();
    say(v, host, tab, activity, cx);
    host.asked();
    tab
}

fn say(
    v: &mut ReviewView,
    host: &FakeHost,
    tab: u64,
    activity: Activity,
    cx: &mut Context<ReviewView>,
) {
    let presence = Presence {
        agent: Agent::Codex,
        activity: Some(activity),
    };
    host.answer([
        Update::State(tab, TabState::Live),
        Update::Agent(tab, Some(presence)),
    ]);
    v.poll_terminals(cx);
}

fn tabs_of(v: &ReviewView, session: u64) -> Vec<u64> {
    let session = v.terminals.sessions.get(session).unwrap();
    session.tabs.iter().map(|t| t.id).collect()
}

/// One changed file whose patch the test rewrites, as an agent editing it would.
#[derive(Clone, Default)]
struct Edited(Arc<Mutex<&'static str>>);

impl pr00fview_core::ports::navigation::Navigation for Edited {
    fn files(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
        Ok(vec![])
    }
    fn search(
        &self,
        _: &Path,
        _: &[PathBuf],
        _: &str,
    ) -> Vec<pr00fview_core::ports::navigation::Hit> {
        vec![]
    }
    fn read(&self, _: &Path, _: &Path) -> io::Result<String> {
        Ok(String::new())
    }
    fn changes(&self, _: &Path) -> io::Result<Vec<pr00fview_core::ports::navigation::Change>> {
        Ok(vec![pr00fview_core::ports::navigation::Change {
            path: "a.rs".into(),
            status: 'M',
        }])
    }
    fn diff(&self, _: &Path, _: &pr00fview_core::ports::navigation::Change) -> io::Result<String> {
        Ok(self.0.lock().unwrap().to_string())
    }
}

/// No folder has files.
struct NoFiles;

impl pr00fview_core::ports::navigation::Navigation for NoFiles {
    fn files(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
        Ok(vec![])
    }
    fn search(
        &self,
        _: &Path,
        _: &[PathBuf],
        _: &str,
    ) -> Vec<pr00fview_core::ports::navigation::Hit> {
        vec![]
    }
    fn read(&self, _: &Path, _: &Path) -> io::Result<String> {
        Ok(String::new())
    }
    fn changes(&self, _: &Path) -> io::Result<Vec<pr00fview_core::ports::navigation::Change>> {
        Ok(vec![])
    }
    fn diff(&self, _: &Path, _: &pr00fview_core::ports::navigation::Change) -> io::Result<String> {
        Ok(String::new())
    }
}

/// The two stored terminals, both shells alive: the first one idle, the second one with a
/// working agent.
fn overview_of_two(
    v: &mut ReviewView,
    cx: &mut Context<ReviewView>,
) -> (FakeHost, [(u64, u64); 2]) {
    let host = FakeHost::default();
    let (list, ids) = stored();
    v.adopt_terminals(list, Box::new(host.clone()), cx);
    let [(_, first), (_, second)] = ids;
    let working = Presence {
        agent: Agent::Codex,
        activity: Some(Activity::Working),
    };
    host.answer([
        Update::Link(Link::Connected),
        Update::Snapshot(vec![(first, TabState::Live), (second, TabState::Live)]),
        Update::Free(first, Some("/w/api".into())),
        Update::Agent(second, Some(working)),
    ]);
    v.poll_terminals(cx);
    v.nav.show_terminals();
    v.place_terminals(cx);
    host.asked();
    (host, ids)
}

/// Two workers of the first terminal, one of them in another project: one waits for an
/// answer and one is done. Gives the orchestrator and the worker that waits.
fn with_workers(v: &mut ReviewView, cx: &mut Context<ReviewView>) -> (FakeHost, u64, u64) {
    let (host, [(first_id, first), (second_id, second)]) = overview_of_two(v, cx);
    v.terminals.sessions.set_spawner(second_id, first);
    let done = v.terminals.sessions.create(Path::new("/w/api"));
    v.terminals.sessions.set_spawner(done, first);
    let presence = |activity| {
        Some(Presence {
            agent: Agent::Codex,
            activity: Some(activity),
        })
    };
    let tab = v.terminals.sessions.get(done).unwrap().active_tab().id;
    host.answer([
        Update::Agent(second, presence(Activity::AwaitingReply)),
        Update::Agent(tab, presence(Activity::Done)),
    ]);
    v.poll_terminals(cx);
    (host, first_id, second_id)
}

fn at(
    project: &str,
    folder: &str,
    branch: &str,
) -> pr00fview_core::domain::terminal_overview::Place {
    pr00fview_core::domain::terminal_overview::Place {
        project: project.into(),
        worktree: folder.into(),
        branch: Some(branch.into()),
    }
}

/// A repository whose worktrees cannot be listed while `.0` is set.
#[derive(Default)]
struct Failing(std::sync::atomic::AtomicBool);

/// A repository whose every folder lists one file.
struct Listed;

impl pr00fview_core::ports::navigation::Navigation for Listed {
    fn files(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
        Ok(vec!["src/lib.rs".into()])
    }
    fn search(
        &self,
        _: &Path,
        _: &[PathBuf],
        _: &str,
    ) -> Vec<pr00fview_core::ports::navigation::Hit> {
        vec![]
    }
    fn read(&self, _: &Path, _: &Path) -> io::Result<String> {
        Ok(String::new())
    }
    fn changes(&self, _: &Path) -> io::Result<Vec<pr00fview_core::ports::navigation::Change>> {
        Ok(vec![])
    }
    fn diff(&self, _: &Path, _: &pr00fview_core::ports::navigation::Change) -> io::Result<String> {
        Ok(String::new())
    }
}

/// Counts the patches asked of each folder, and answers what each one holds.
#[derive(Clone, Default)]
struct Folders(Arc<std::sync::Mutex<std::collections::HashMap<PathBuf, &'static str>>>);

impl pr00fview_core::ports::navigation::Navigation for Folders {
    fn files(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
        Ok(vec![])
    }
    fn search(
        &self,
        _: &Path,
        _: &[PathBuf],
        _: &str,
    ) -> Vec<pr00fview_core::ports::navigation::Hit> {
        vec![]
    }
    fn read(&self, _: &Path, _: &Path) -> io::Result<String> {
        Ok(String::new())
    }
    fn changes(&self, _: &Path) -> io::Result<Vec<pr00fview_core::ports::navigation::Change>> {
        Ok(vec![pr00fview_core::ports::navigation::Change {
            path: "a.rs".into(),
            status: 'M',
        }])
    }
    fn diff(
        &self,
        root: &Path,
        _: &pr00fview_core::ports::navigation::Change,
    ) -> io::Result<String> {
        let patches = self.0.lock().unwrap();
        Ok(patches.get(root).copied().unwrap_or("+one\n").to_string())
    }
}

/// An approved command of the open project that is not running.
fn idle_command(id: u64, label: &str, last: Option<Outcome>) -> CommandEntry {
    CommandEntry {
        declaration: Declaration {
            allow_args: false,
            args: Vec::new(),
            id,
            folder: "terminals".into(),
            label: label.into(),
            command: format!("make {label}"),
            overrides: false,
            kind: Kind::of(label),
            approved: true,
            longest: None,
            last,
        },
        run: None,
        log: None,
        tabs: None,
    }
}

fn hear(
    v: &mut ReviewView,
    host: &FakeHost,
    entries: &[CommandEntry],
    cx: &mut Context<ReviewView>,
) {
    host.answer([Update::Commands(entries.to_vec(), Limit::default())]);
    v.poll_terminals(cx);
}

/// The AI choices as every window reads them from disk, written from another thread.
static CHOICES: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

fn choices_on_disk(
    changes: &[(pr00fview_core::domain::agent::AiFeature, bool)],
) -> io::Result<String> {
    use pr00fview_core::domain::agent::AiFeature;
    let mut stored = CHOICES.lock().unwrap();
    for &(feature, on) in changes {
        let before = stored.clone();
        *stored = AiFeature::stored(|f| if f == feature { on } else { f.chosen(&before) });
    }
    Ok(stored.clone())
}

fn listed(v: &ReviewView) -> Vec<u64> {
    v.terminals.sessions.all().iter().map(|s| s.id).collect()
}

fn ids(entries: Vec<&CommandEntry>) -> Vec<u64> {
    entries.iter().map(|e| e.declaration.id).collect()
}
