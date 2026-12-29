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

#[test]
fn reopening_shows_the_list_at_once_and_returns_to_a_live_terminal_without_launching() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        let (list, [(_, first), (second_id, second)]) = stored();

        v.adopt_terminals(list, Box::new(host.clone()), cx);
        assert_eq!(v.terminals.sessions.len(), 2);
        assert!(!v.terminals.shown);
        assert_eq!(host.asked(), [Command::Connect]);

        host.answer([
            Update::Link(Link::Connected),
            Update::Snapshot(vec![(second, TabState::Live)]),
        ]);
        v.poll_terminals(cx);

        assert!(v.terminals.shown);
        assert_eq!(v.terminals.selected, Some(second_id));
        assert_eq!(host.asked(), [Command::Show(Some(second))]);
        // The terminal whose process the service no longer has is closed; nothing runs again.
        assert!(v.terminals.sessions.tab(first).is_none());
        assert_eq!(v.terminals.sessions.len(), 1);
    });
}

#[test]
fn a_new_session_opens_the_default_agent_first() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        v.adopt_terminals(SavedList::default(), Box::new(host.clone()), cx);
        let pasted = |host: &FakeHost| -> Vec<String> {
            let asked = host.asked().into_iter();
            asked
                .filter_map(|c| match c {
                    Command::Paste(line) => Some(line),
                    _ => None,
                })
                .collect()
        };
        let load = |agent: &'static str, ai: &'static str| {
            crate::ui::load_preferences(move |name| match name {
                "default-agent" => Ok(agent.into()),
                "ai" => Ok(ai.into()),
                _ => Err(io::ErrorKind::NotFound.into()),
            });
        };
        // Nothing chosen: only the shell, as before.
        v.add_terminal(cx);
        assert_eq!(pasted(&host), [""; 0]);

        load("codex", "");
        let id = v.add_terminal(cx);
        assert_eq!(pasted(&host), ["codex"]);
        // Another tab of the session is a plain shell.
        v.terminals.sessions.open_tab(id);
        assert_eq!(pasted(&host), [""; 0]);

        load("codex", "agents=off");
        v.add_terminal(cx);
        assert_eq!(pasted(&host), [""; 0]);
    });
}

#[test]
fn the_closed_side_bar_lists_each_terminal_workspace_with_what_waits_on_the_user() {
    with_view(|v, cx| {
        let (list, [(first_id, first), (second_id, _)]) = stored();
        let host = FakeHost::default();
        v.adopt_terminals(list, Box::new(host.clone()), cx);
        let presence = Presence {
            agent: Agent::Codex,
            activity: Some(Activity::AwaitingReply),
        };
        host.answer([Update::Agent(first, Some(presence))]);
        v.poll_terminals(cx);
        v.terminals.selected = Some(second_id);

        let marks = v.terminal_marks();

        let shown: Vec<_> = marks
            .iter()
            .map(|m| (m.id, m.initial.as_str(), m.selected, m.attention))
            .collect();
        let amber = crate::ui::theme::ink::amber();
        assert_eq!(
            shown,
            [
                (first_id, "A", false, Some(amber)),
                (second_id, "W", true, None)
            ]
        );
    });
}

#[test]
fn a_terminal_that_no_longer_runs_is_not_returned_to() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        let (list, _) = stored();
        v.adopt_terminals(list, Box::new(host.clone()), cx);
        host.answer([Update::Snapshot(vec![])]);

        v.poll_terminals(cx);

        assert!(!v.terminals.shown);
        assert_eq!(host.asked(), [Command::Connect]);
    });
}

#[test]
fn every_command_of_a_project_opens_in_one_workspace() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        v.adopt_terminals(SavedList::default(), Box::new(host.clone()), cx);
        host.answer([Update::Link(Link::Connected)]);
        v.poll_terminals(cx);
        v.root = Some("/work/app".into());
        // One of the user's own in the same folder is left alone.
        let own = v.add_terminal_in(Path::new("/work/app"), cx);
        host.asked();

        let mut tab =
            |folder: &str, line: &str| v.command_tab(Path::new(folder), line, cx).map(|t| t.0);
        let run = tab("/work/app/lib", "cargo run");
        let test = tab("/work/app", "cargo test");
        assert_eq!(v.terminals.sessions.len(), 2);
        assert_eq!(v.terminals.sessions.get(own).unwrap().tabs.len(), 1);
        let shared = v.terminals.sessions.get(v.terminals.selected.unwrap());
        let shared = shared.unwrap().clone();
        assert_eq!(shared.name, "app · run");
        assert_eq!(shared.tab_name(run.unwrap()), Some("cargo run"));
        assert_eq!(shared.tab_name(test.unwrap()), Some("cargo test"));
        assert_eq!(v.terminals.dock_tab, test);
        // Each runs in its own folder, whatever the workspace's is.
        let folders: Vec<_> = host
            .asked()
            .into_iter()
            .filter_map(|asked| match asked {
                Command::Launch { tab, cwd } => Some((Some(tab), cwd)),
                _ => None,
            })
            .collect();
        assert_eq!(
            folders,
            [(run, "/work/app/lib".into()), (test, "/work/app".into())]
        );

        v.root = Some("/work/other".into());
        v.command_tab(Path::new("/work/other"), "cargo run", cx);
        assert_eq!(v.terminals.sessions.len(), 3);
    });
}

#[test]
fn a_command_opens_a_terminal_only_when_those_of_the_project_are_in_use() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        v.adopt_terminals(SavedList::default(), Box::new(host.clone()), cx);
        host.answer([Update::Link(Link::Connected)]);
        v.poll_terminals(cx);
        v.root = Some("/work/app".into());
        // One of the user's own is not taken, though it waits.
        let own = v.add_terminal_in(Path::new("/work/app"), cx);
        let own = v.terminals.sessions.get(own).unwrap().active_tab().id;
        let waits = |tab, folder: Option<&str>| Update::Free(tab, folder.map(Into::into));
        host.answer([
            Update::State(own, TabState::Live),
            waits(own, Some("/work/app")),
        ]);
        v.poll_terminals(cx);

        let app = Path::new("/work/app");
        let (first, typed) = v.command_tab(app, "cargo run", cx).unwrap();
        assert!(first != own && !typed.reused);
        host.answer([Update::State(first, TabState::Live)]);
        v.poll_terminals(cx);
        // It is still running.
        let (second, typed) = v.command_tab(app, "cargo check", cx).unwrap();
        assert!(second != first && !typed.reused);
        host.answer([
            Update::State(second, TabState::Live),
            waits(first, Some("/work/app")),
            waits(second, Some("/work/app")),
        ]);
        v.poll_terminals(cx);
        host.asked();

        // The one that ran it before.
        let (tab, typed) = v.command_tab(app, "cargo check", cx).unwrap();
        assert_eq!((tab, typed.reused), (second, true));
        assert_eq!(typed.line, "cargo check");
        v.type_line(typed);
        let asked = host.asked();
        assert!(!asked.iter().any(|c| matches!(c, Command::Launch { .. })));
        let typed: Vec<_> = asked
            .iter()
            .filter_map(|c| match c {
                Command::Key(press) => Some(press.key.as_str()),
                Command::Paste(line) => Some(line.as_str()),
                _ => None,
            })
            .collect();
        #[cfg(not(windows))]
        assert_eq!(typed, ["e", "u", "cargo check", "enter"]);
        #[cfg(windows)]
        assert_eq!(typed, ["escape", "cargo check", "enter"]);
        assert_eq!(v.terminals.dock_tab, Some(second));

        // A folder that would be typed as a command is never gone to.
        let broken = Path::new("/work/app/a\nrm b");
        assert!(!v.command_tab(broken, "cargo test", cx).unwrap().1.reused);

        // Pressed again before the service says anything, it takes the other one.
        let lib = Path::new("/work/app/a b");
        let (tab, typed) = v.command_tab(lib, "cargo test", cx).unwrap();
        #[cfg(not(windows))]
        {
            assert_eq!(tab, first);
            assert_eq!(typed.line, "cd '/work/app/a b' && cargo test");
            let session = v.terminals.sessions.get(v.terminals.selected.unwrap());
            assert_eq!(session.unwrap().tab_name(first), Some("cargo test"));
        }
        #[cfg(windows)]
        assert!(tab != first && !typed.reused);
        assert!(!v.command_tab(app, "cargo run", cx).unwrap().1.reused || cfg!(windows));

        // With no service to say so, nothing is known to wait.
        host.answer([waits(second, Some("/work/app"))]);
        v.poll_terminals(cx);
        host.answer([Update::Link(Link::Reconnecting)]);
        v.poll_terminals(cx);
        assert!(v.terminals.free.is_empty());
    });
}

#[test]
fn the_panel_shows_a_shell_under_the_code_and_closing_it_ends_nothing() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        v.adopt_terminals(SavedList::default(), Box::new(host.clone()), cx);
        host.answer([Update::Link(Link::Connected)]);
        v.poll_terminals(cx);
        host.asked();

        let id = v.add_terminal(cx);
        v.leave_terminal(cx);
        host.asked();

        // With none chosen, the panel gets a new tab of its own.
        v.choose_dock_tab(cx);
        v.terminals.docked = true;
        v.sync_terminals();
        let tab = v.terminals.dock_tab.unwrap();
        assert_eq!(v.terminals.sessions.get(id).unwrap().tabs.len(), 2);
        assert!(!v.terminals.shown);
        assert!(host.asked().contains(&Command::Show(Some(tab))));

        // Choosing again keeps it, and another tab selected over it changes nothing.
        let first = v.terminals.sessions.get(id).unwrap().tabs[0].id;
        v.terminals.sessions.select_tab(id, first);
        v.choose_dock_tab(cx);
        v.sync_terminals();
        assert_eq!(v.terminals.current_tab().unwrap().id, tab);

        v.terminals.docked = false;
        v.sync_terminals();
        let asked = host.asked();
        assert!(asked.contains(&Command::Show(None)));
        assert!(!asked.iter().any(|c| matches!(c, Command::Close { .. })));
    });
}

#[test]
fn a_new_terminal_launches_one_shell_and_closing_it_asks_first() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        v.adopt_terminals(SavedList::default(), Box::new(host.clone()), cx);
        assert_eq!(host.asked(), []);

        let id = v.add_terminal(cx);
        let tab = v.terminals.sessions.get(id).unwrap().active_tab().id;
        let cwd = v.terminals.sessions.get(id).unwrap().cwd.clone();
        assert_eq!(
            host.asked(),
            [Command::Launch { tab, cwd }, Command::Show(Some(tab))]
        );

        host.answer([
            Update::Link(Link::Connected),
            Update::State(tab, TabState::Live),
        ]);
        v.poll_terminals(cx);
        assert!(v.terminals.writable());

        v.request_close_terminal(id, cx);
        assert_eq!(host.asked(), []);
        v.answer_close(CloseAnswer::Accept, cx);
        assert!(v.terminals.sessions.is_empty());
        assert!(!v.terminals.shown);
        assert_eq!(host.asked(), [Command::Close { tab }, Command::Show(None)]);
    });
}

#[test]
fn while_reconnecting_nothing_is_written_or_ended() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        v.adopt_terminals(SavedList::default(), Box::new(host.clone()), cx);
        let id = v.add_terminal(cx);
        let tab = v.terminals.sessions.get(id).unwrap().active_tab().id;
        host.answer([
            Update::State(tab, TabState::Live),
            Update::Link(Link::Reconnecting),
        ]);
        v.poll_terminals(cx);
        host.asked();

        assert!(!v.terminals.writable());
        // Its process could not be ended, so it is not offered.
        v.request_close_terminal(id, cx);
        assert_eq!(v.terminals.closing, None);
        v.close_tab(tab, cx);
        assert_eq!(v.terminals.sessions.len(), 1);
        assert_eq!(host.asked(), []);
    });
}

#[test]
fn closing_the_only_tab_asks_and_cancel_changes_nothing() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        let (list, [(first_id, first), (second_id, second)]) = stored();
        v.adopt_terminals(list, Box::new(host.clone()), cx);
        host.answer([
            Update::Link(Link::Connected),
            Update::Snapshot(vec![(first, TabState::Live), (second, TabState::Live)]),
        ]);
        v.poll_terminals(cx);
        host.asked();

        v.close_tab(second, cx);
        assert_eq!(v.terminals.closing, Some(second_id));
        v.answer_close(CloseAnswer::Cancel, cx);
        assert_eq!(v.terminals.closing, None);
        assert_eq!(v.terminals.sessions.len(), 2);
        assert_eq!(host.asked(), []);

        v.close_tab(second, cx);
        v.answer_close(CloseAnswer::Accept, cx);
        // The neighbor takes over.
        assert_eq!(v.terminals.sessions.len(), 1);
        assert_eq!(v.terminals.selected, Some(first_id));
        assert!(v.terminals.shown);
        assert_eq!(
            host.asked(),
            [Command::Close { tab: second }, Command::Show(Some(first))]
        );
        // Accepting once does not silence the question.
        v.request_close_terminal(first_id, cx);
        assert_eq!(v.terminals.closing, Some(first_id));
    });
}

#[test]
fn do_not_show_again_is_saved_and_the_next_close_is_immediate() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        let (list, [(first_id, first), (second_id, second)]) = stored();
        v.adopt_terminals(list, Box::new(host.clone()), cx);
        host.answer([
            Update::Link(Link::Connected),
            Update::Snapshot(vec![(first, TabState::Live), (second, TabState::Live)]),
        ]);
        v.poll_terminals(cx);

        v.request_close_terminal(second_id, cx);
        v.answer_close(CloseAnswer::DontAskAgain, cx);
        assert!(v.terminals.saved.close_without_asking);
        assert!(
            host.sent
                .lock()
                .unwrap()
                .iter()
                .any(|c| matches!(c, Command::Save(list) if list.close_without_asking))
        );

        v.close_tab(first, cx);
        assert_eq!(v.terminals.closing, None);
        assert_eq!(v.terminals.sessions.len(), 0);
        assert_eq!(v.terminals.sessions.get(first_id), None);
        // Nothing is left to show.
        assert!(!v.terminals.shown);
    });
}

#[test]
fn a_background_agent_is_marked_without_moving_anything_or_answering() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        let (list, [(first_id, first), (second_id, second)]) = stored();
        v.adopt_terminals(list, Box::new(host.clone()), cx);
        host.answer([
            Update::Link(Link::Connected),
            Update::Snapshot(vec![(first, TabState::Live), (second, TabState::Live)]),
        ]);
        v.poll_terminals(cx);
        host.asked();
        let saved = v.terminals.saved.clone();

        let presence = Presence {
            agent: Agent::Codex,
            activity: Some(Activity::AwaitingReply),
        };
        host.answer([Update::Agent(first, Some(presence))]);
        v.poll_terminals(cx);

        let session = v.terminals.sessions.get(first_id).unwrap();
        assert_eq!(session.name, "api");
        assert_eq!(v.terminals.session_agent(session), Some(presence));
        assert_eq!(v.terminals.selected, Some(second_id));
        // Nothing is typed, shown or stored because of it.
        assert_eq!(host.asked(), []);
        assert_eq!(v.terminals.saved, saved);

        // Another tab of the session with less to say does not hide it.
        let other = v.terminals.sessions.open_tab(first_id).unwrap();
        let idle = Presence {
            agent: Agent::Pi,
            activity: None,
        };
        host.answer([Update::Agent(other, Some(idle))]);
        v.poll_terminals(cx);
        let session = v.terminals.sessions.get(first_id).unwrap();
        assert_eq!(v.terminals.session_agent(session), Some(presence));

        // An ended shell or a lost service leaves nothing that looks current.
        host.answer([Update::State(first, TabState::Ended(None))]);
        v.poll_terminals(cx);
        let session = v.terminals.sessions.get(first_id).unwrap();
        assert_eq!(v.terminals.session_agent(session), Some(idle));
        host.answer([Update::Link(Link::Reconnecting)]);
        v.poll_terminals(cx);
        let session = v.terminals.sessions.get(first_id).unwrap();
        assert_eq!(v.terminals.session_agent(session), None);
    });
}

#[test]
fn terminals_the_service_no_longer_holds_are_closed() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        let (list, [(_, first), (second_id, _)]) = stored();
        v.adopt_terminals(list, Box::new(host.clone()), cx);
        host.answer([Update::Snapshot(vec![(first, TabState::Live)])]);

        v.poll_terminals(cx);

        assert_eq!(v.terminals.sessions.len(), 1);
        assert!(v.terminals.sessions.get(second_id).is_none());
        assert!(!v.terminals.shown);
    });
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

fn resumed(tab: u64, session: &str, worker: bool) -> Command {
    Command::Agent(AgentCommand::StartProfile {
        tab,
        cwd: "/w/api".into(),
        agent: Agent::ClaudeCode,
        first: None,
        tuning: Default::default(),
        resume: Some(Resume {
            session: session.into(),
            worker,
        }),
        profile: None,
    })
}

#[test]
fn a_chat_the_service_lost_comes_back_on_its_conversation_and_a_shell_closes() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        let (list, [(first_id, first), (second_id, _)]) = stored_chat();
        v.adopt_terminals(list, Box::new(host.clone()), cx);
        host.asked();
        host.answer([Update::Link(Link::Connected), Update::Snapshot(vec![])]);

        v.poll_terminals(cx);

        assert!(v.terminals.sessions.get(second_id).is_none());
        assert_eq!(
            v.terminals
                .sessions
                .get(first_id)
                .unwrap()
                .active_tab()
                .state,
            TabState::Starting
        );
        let asked = host.asked();
        assert!(asked.contains(&resumed(first, "abc", false)), "{asked:?}");
        // It was on screen, so it is returned to.
        assert!(v.terminals.shown);
    });
}

#[test]
fn a_chat_the_service_still_holds_is_not_started_again() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        let (list, [(_, first), _]) = stored_chat();
        v.adopt_terminals(list, Box::new(host.clone()), cx);
        host.asked();
        host.answer([Update::Snapshot(vec![(first, TabState::Live)])]);

        v.poll_terminals(cx);

        let started = |c: &Command| matches!(c, Command::Agent(AgentCommand::StartProfile { .. }));
        assert!(!host.asked().iter().any(started));
    });
}

#[test]
fn the_conversation_of_a_chat_follows_what_the_service_says() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        let (list, [(_, first), _]) = stored_chat();
        v.adopt_terminals(list, Box::new(host.clone()), cx);

        host.answer([Update::Resumable(first, Some("next".into()))]);
        v.poll_terminals(cx);
        assert_eq!(v.terminals.saved.sessions.conversation(first), Some("next"));

        // Cleared with /new or /clear: the old one does not come back.
        host.answer([Update::Resumable(first, None)]);
        v.poll_terminals(cx);
        assert_eq!(v.terminals.saved.sessions.conversation(first), None);
    });
}

#[test]
fn a_chat_whose_agent_cannot_start_stays_a_chat() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        let (list, [(_, first), _]) = stored_chat();
        v.adopt_terminals(list, Box::new(host.clone()), cx);
        host.asked();
        host.answer([Update::Failed(Fault::AgentNotStarted {
            tab: first,
            why: "claude could not start".into(),
        })]);

        v.poll_terminals(cx);

        assert!(v.terminals.sessions.is_integrated(first));
        assert_eq!(v.terminals.sessions.conversation(first), Some("abc"));
        assert!(v.terminals.problem.is_some());
        assert_eq!(host.asked(), []);
    });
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

#[test]
fn an_agent_that_asks_or_finishes_plays_the_chosen_sound() {
    let sounds = Arc::new(FakeSounds::default());
    let player = sounds.clone();
    gpui_platform::headless().run(move |cx| {
        crate::ui::sounds::set_stored("finished=/s/done.oga\nquestion=/s/ask.oga");
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        services.sounds = player;
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        view.update(cx, |v, cx| {
            let host = FakeHost::default();
            let (list, [(_, first), (_, second)]) = stored();
            v.adopt_terminals(list, Box::new(host.clone()), cx);
            let presence = |activity| {
                Some(Presence {
                    agent: Agent::ClaudeCode,
                    activity: Some(activity),
                })
            };
            host.answer([
                Update::Link(Link::Connected),
                Update::Snapshot(vec![(first, TabState::Live), (second, TabState::Live)]),
                // Already done when the window connected: silent.
                Update::Agent(second, presence(Activity::Done)),
                Update::Agent(first, presence(Activity::Working)),
                Update::Agent(first, presence(Activity::AwaitingReply)),
                Update::Agent(first, presence(Activity::Working)),
                Update::Agent(first, presence(Activity::Done)),
            ]);
            v.poll_terminals(cx);
        });
        stop_after(cx, 50, |_| {});
    });
    crate::ui::sounds::set_stored("");
    let mut played = sounds.0.lock().unwrap().clone();
    played.sort();
    assert_eq!(
        played,
        ["/s/ask.oga", "/s/done.oga"].map(std::path::PathBuf::from)
    );
}

#[test]
fn the_sounds_can_be_off_or_heard_even_from_the_terminal_on_screen() {
    for (when, heard) in [("never", 0), ("unseen", 1), ("always", 2)] {
        let sounds = Arc::new(FakeSounds::default());
        let player = sounds.clone();
        gpui_platform::headless().run(move |cx| {
            crate::ui::sounds::set_stored(&format!("when={when}\nquestion=/s/ask.oga"));
            let mut services = services_with(
                Arc::new(|_| Err(io::Error::other("not under test"))),
                no_statements().check,
                no_statements().accept,
                no_statements().undo,
            );
            services.sounds = player;
            let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
            view.update(cx, |v, cx| {
                let host = FakeHost::default();
                let (list, [(_, hidden), (_, seen)]) = stored();
                v.adopt_terminals(list, Box::new(host.clone()), cx);
                v.terminals.window_active = true;
                let asks = Some(Presence {
                    agent: Agent::ClaudeCode,
                    activity: Some(Activity::AwaitingReply),
                });
                host.answer([
                    Update::Link(Link::Connected),
                    Update::Snapshot(vec![(hidden, TabState::Live), (seen, TabState::Live)]),
                    Update::Agent(seen, asks),
                    Update::Agent(hidden, asks),
                ]);
                v.poll_terminals(cx);
            });
            stop_after(cx, 50, |_| {});
        });
        crate::ui::sounds::set_stored("");
        assert_eq!(sounds.0.lock().unwrap().len(), heard, "{when}");
    }
}

#[test]
fn only_the_terminal_on_screen_in_an_active_window_is_silent() {
    let sounds = Arc::new(FakeSounds::default());
    let player = sounds.clone();
    gpui_platform::headless().run(move |cx| {
        crate::ui::sounds::set_stored("finished=/s/done.oga\nquestion=/s/ask.oga");
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        services.sounds = player;
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        view.update(cx, |v, cx| {
            let host = FakeHost::default();
            let (list, [(_, hidden), (_, seen)]) = stored();
            v.adopt_terminals(list, Box::new(host.clone()), cx);
            host.answer([
                Update::Link(Link::Connected),
                Update::Snapshot(vec![(hidden, TabState::Live), (seen, TabState::Live)]),
            ]);
            v.poll_terminals(cx);
            let mut report = |v: &mut ReviewView, tab, activity| {
                host.answer([Update::Agent(
                    tab,
                    Some(Presence {
                        agent: Agent::ClaudeCode,
                        activity: Some(activity),
                    }),
                )]);
                v.poll_terminals(cx);
            };
            v.terminals.window_active = true;
            // On screen and focused: silent.
            report(v, seen, Activity::AwaitingReply);
            // Another terminal is not being looked at.
            report(v, hidden, Activity::AwaitingReply);
            // Nor is this one while something else covers the terminals.
            v.terminals.shown = false;
            report(v, seen, Activity::Done);
            // Nor with the window in the background.
            v.terminals.shown = true;
            v.terminals.window_active = false;
            report(v, seen, Activity::AwaitingReply);
        });
        stop_after(cx, 50, |_| {});
    });
    crate::ui::sounds::set_stored("");
    let mut played = sounds.0.lock().unwrap().clone();
    played.sort();
    assert_eq!(
        played,
        ["/s/ask.oga", "/s/ask.oga", "/s/done.oga"].map(std::path::PathBuf::from)
    );
}

#[test]
fn arrows_and_tab_choose_a_button_of_the_close_question_and_enter_presses_it() {
    gpui_platform::headless().run(|cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let open = cx.open_window(Default::default(), |_, cx| {
            cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx))
        });
        cx.spawn(async move |cx| {
            let window = open.await.expect("window");
            window
                .update(cx, |v, window, cx| {
                    v.adopt_terminals(SavedList::default(), Box::new(FakeHost::default()), cx);
                    let id = v.add_terminal(cx);
                    let mut press =
                        |v: &mut ReviewView, keys: &'static str, cx: &mut Context<_>| {
                            let stroke = gpui::Keystroke::parse(keys).expect("keystroke");
                            v.modal_keystroke(&stroke, window, cx);
                        };

                    v.ask_close(id, Vec::new(), cx);
                    // «Cancel» is the last one, and Enter presses it at first.
                    assert_eq!(v.close_answers().last(), Some(&CloseAnswer::Cancel));
                    press(v, "enter", cx);
                    assert_eq!((v.terminals.closing, v.terminals.sessions.len()), (None, 1));

                    // The answers change when the agent stops or starts; the chosen one does not.
                    let tab = v.terminals.sessions.get(id).unwrap().active_tab().id;
                    let working = Presence {
                        agent: Agent::Codex,
                        activity: Some(Activity::Working),
                    };
                    v.terminals.agents.insert(tab, working);
                    v.ask_close(id, Vec::new(), cx);
                    assert_eq!(v.close_answers().len(), 2);
                    v.terminals.agents.clear();
                    assert_eq!(v.close_answers().len(), 3);
                    press(v, "enter", cx);
                    assert_eq!((v.terminals.closing, v.terminals.sessions.len()), (None, 1));
                    assert!(!v.terminals.close_without_asking);
                    // One that is no longer offered gives way to «Cancel».
                    v.ask_close(id, Vec::new(), cx);
                    press(v, "left", cx);
                    v.terminals.agents.insert(tab, working);
                    press(v, "enter", cx);
                    assert_eq!((v.terminals.closing, v.terminals.sessions.len()), (None, 1));
                    v.terminals.agents.clear();

                    v.ask_close(id, Vec::new(), cx);
                    for keys in ["right", "tab", "tab", "shift-tab", "left", "down", "left"] {
                        press(v, keys, cx);
                    }
                    assert_eq!(v.close_place(), 0);
                    press(v, "enter", cx);
                    assert_eq!((v.terminals.closing, v.terminals.sessions.len()), (None, 0));
                })
                .expect("view");
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#[test]
fn leaving_the_name_input_keeps_the_typed_name_as_enter_does() {
    gpui_platform::headless().run(|cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let open = cx.open_window(Default::default(), |_, cx| {
            cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx))
        });
        cx.spawn(async move |cx| {
            let window = open.await.expect("window");
            window
                .update(cx, |v, window, cx| {
                    v.adopt_terminals(SavedList::default(), Box::new(FakeHost::default()), cx);
                    let id = v.add_terminal(cx);
                    v.name_terminal(id, window, cx);
                    v.type_in_name("review", cx);
                    v.finish_rename(cx);
                    let name = |v: &ReviewView| v.terminals.sessions.get(id).unwrap().name.clone();
                    let kept = name(v);
                    assert!(kept.ends_with("review"), "{kept}");
                    // Nothing is being named any more: leaving again changes nothing.
                    v.type_in_name("more", cx);
                    v.finish_rename(cx);
                    assert_eq!(name(v), kept);
                })
                .expect("view");
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#[test]
fn control_t_adds_a_window_to_the_terminal_and_creates_one_only_without_any() {
    gpui_platform::headless().run(|cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let open = cx.open_window(Default::default(), |_, cx| {
            cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx))
        });
        cx.spawn(async move |cx| {
            let window = open.await.expect("window");
            window
                .update(cx, |v, window, cx| {
                    v.adopt_terminals(SavedList::default(), Box::new(FakeHost::default()), cx);
                    let count = |v: &ReviewView| {
                        let selected = v.terminals.selected.expect("terminal");
                        let tabs = v.terminals.sessions.get(selected).unwrap().tabs.len();
                        (v.terminals.sessions.len(), tabs)
                    };

                    v.new_window(window, cx);
                    assert_eq!(count(v), (1, 1));
                    v.new_window(window, cx);
                    assert_eq!(count(v), (1, 2));
                    // From the code, it goes to the terminal that was selected.
                    v.back_to_code(window, cx);
                    v.new_window(window, cx);
                    assert_eq!(count(v), (1, 3));
                    assert!(v.terminals.shown);
                })
                .expect("view");
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#[test]
fn alt_picks_and_steps_through_the_terminal_tabs_and_shift_moves_them() {
    gpui_platform::headless().run(|cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let open = cx.open_window(Default::default(), |_, cx| {
            cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx))
        });
        cx.spawn(async move |cx| {
            let window = open.await.expect("window");
            window
                .update(cx, |v, window, cx| {
                    v.adopt_terminals(SavedList::default(), Box::new(FakeHost::default()), cx);
                    v.new_window(window, cx);
                    v.new_window(window, cx);
                    v.new_window(window, cx);
                    let id = v.terminals.selected.expect("terminal");
                    let state = |v: &ReviewView| {
                        let session = v.terminals.sessions.get(id).unwrap();
                        let numbers: Vec<u32> = session.tabs.iter().map(|t| t.number).collect();
                        (numbers, session.active_tab().number)
                    };
                    // A focused program keeps the Ctrl arrows, even with files open.
                    v.windows.files.push(WindowRef::File("/w/a.rs".into()));
                    for keys in ["ctrl-left", "ctrl-right", "ctrl-shift-left"] {
                        let stroke = gpui::Keystroke::parse(keys).expect("keystroke");
                        assert!(!v.window_keystroke(&stroke, window, cx), "{keys}");
                    }
                    let mut press = |v: &mut ReviewView, keys: &'static str| {
                        let stroke = gpui::Keystroke::parse(keys).expect("keystroke");
                        assert!(v.window_keystroke(&stroke, window, cx), "{keys}");
                    };

                    press(v, "alt-1");
                    assert_eq!(state(v), (vec![1, 2, 3], 1));
                    press(v, "alt-left");
                    assert_eq!(state(v), (vec![1, 2, 3], 3));
                    press(v, "alt-shift-right");
                    assert_eq!(state(v), (vec![3, 2, 1], 3));
                    press(v, "alt-shift-2");
                    assert_eq!(state(v), (vec![2, 3, 1], 3));
                })
                .expect("view");
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#[test]
fn a_pinned_terminal_tab_cannot_be_closed() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        v.adopt_terminals(SavedList::default(), Box::new(host.clone()), cx);
        let id = v.add_terminal(cx);
        let first = v.terminals.sessions.get(id).unwrap().active_tab().id;
        let second = v.terminals.sessions.open_tab(id).unwrap();
        v.toggle_pin(WindowRef::Tab(first), cx);
        // A running process can only be ended over a connection.
        host.answer([Update::Link(Link::Connected)]);
        v.poll_terminals(cx);
        host.asked();

        v.close_tab(first, cx);
        v.request_close_terminal(id, cx);
        assert_eq!(v.terminals.closing, None);
        assert_eq!(v.terminals.sessions.get(id).unwrap().tabs.len(), 2);
        assert_eq!(host.asked(), []);

        v.close_others(WindowRef::Tab(second), cx);
        assert_eq!(v.terminals.sessions.get(id).unwrap().tabs.len(), 2);

        v.toggle_pin(WindowRef::Tab(first), cx);
        v.close_others(WindowRef::Tab(second), cx);
        assert!(v.terminals.sessions.tab(first).is_none());
        assert!(v.terminals.sessions.tab(second).is_some());
    });
}

#[test]
fn hovering_tells_a_program_that_captures_the_mouse_once_per_cell() {
    use pr00fview_core::ports::terminal::MouseAction;
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    gpui_platform::headless().run(move |cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        view.update(cx, |v, cx| {
            let (host, [_, (session, tab)]) = connected(v, cx);
            v.show_terminal(session, cx);
            let screen = |mouse| Screen {
                columns: 80,
                rows: 4,
                mouse,
                ..Screen::default()
            };
            let show = |v: &mut ReviewView, cx: &mut Context<ReviewView>, mouse| {
                host.answer([Update::Screen(tab, Arc::new(screen(mouse)))]);
                v.poll_terminals(cx);
                host.asked();
            };
            // The grid is not drawn yet: a cell is one pixel wide.
            let hover = |v: &mut ReviewView, x: f32, shift: bool| {
                v.drag_terminal(&gpui::MouseMoveEvent {
                    position: gpui::point(px(x), px(0.)),
                    pressed_button: None,
                    modifiers: gpui::Modifiers {
                        shift,
                        ..Default::default()
                    },
                });
                let moved = |c: &Command| match c {
                    Command::Mouse {
                        action: MouseAction::Move,
                        at,
                        ..
                    } => Some(at.column),
                    _ => None,
                };
                host.asked().iter().filter_map(moved).collect::<Vec<_>>()
            };
            show(v, cx, false);
            assert!(hover(v, 3., false).is_empty());
            show(v, cx, true);
            assert_eq!(hover(v, 3., false), [3]);
            assert!(hover(v, 3.4, false).is_empty());
            assert_eq!(hover(v, 4., false), [4]);
            // Shift keeps the pointer here, as it does the buttons.
            assert!(hover(v, 5., true).is_empty());
            // Past the last column is the last column.
            assert_eq!(hover(v, 500., false), [79]);
        });
        finished.set(true);
        cx.spawn(async move |cx| cx.update(|cx| cx.quit())).detach();
    });
    assert!(done.get(), "the script did not finish");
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

#[test]
fn parallel_planning_follows_the_selected_agent_and_service() {
    with_view(|v, cx| {
        let (host, [_, (id, tab)]) = connected(v, cx);
        say(v, &host, tab, Activity::Done, cx);
        assert!(v.planning_target().is_err());
        host.answer([Update::Planning(vec![tab])]);
        v.poll_terminals(cx);
        assert_eq!(v.planning_target(), Ok((tab, true)));
        let other = agent_tab(v, &host, id, Activity::Done, cx);
        assert_eq!(v.planning_target(), Ok((other, false)));
        host.answer([Update::Link(Link::Reconnecting)]);
        v.poll_terminals(cx);
        assert!(v.planning_target().is_err());
    });
}

#[test]
fn closing_a_tab_with_an_agent_in_progress_always_asks() {
    with_view(|v, cx| {
        let (host, [_, (id, first)]) = connected(v, cx);
        v.request_close_terminal(id, cx);
        v.answer_close(CloseAnswer::Cancel, cx);
        v.terminals.close_without_asking = true;

        for activity in [Activity::Working, Activity::AwaitingReply] {
            let tab = agent_tab(v, &host, id, activity, cx);
            v.close_tab(tab, cx);
            assert_eq!(v.terminals.closing, Some(id));
            assert_eq!(
                v.close_answers(),
                [CloseAnswer::Cancel, CloseAnswer::Accept]
            );
            v.answer_close(CloseAnswer::Cancel, cx);
            assert!(tabs_of(v, id).contains(&tab));
            assert_eq!(host.asked(), []);

            v.close_tab(tab, cx);
            v.answer_close(CloseAnswer::Accept, cx);
            assert_eq!(tabs_of(v, id), [first]);
            assert!(host.asked().contains(&Command::Close { tab }));
        }

        // A finished agent closes as before.
        let done = agent_tab(v, &host, id, Activity::Done, cx);
        v.close_tab(done, cx);
        assert_eq!(v.terminals.closing, None);
        assert_eq!(tabs_of(v, id), [first]);
    });
}

#[test]
fn closing_a_workspace_with_an_agent_in_progress_ignores_dont_ask_again() {
    with_view(|v, cx| {
        let (host, [(other, other_tab), (id, tab)]) = connected(v, cx);
        v.terminals.close_without_asking = true;
        say(v, &host, tab, Activity::Working, cx);
        host.asked();

        v.request_close_terminal(id, cx);
        assert_eq!(v.terminals.closing, Some(id));
        v.answer_close(CloseAnswer::Accept, cx);
        assert_eq!(v.terminals.sessions.get(id), None);

        say(v, &host, other_tab, Activity::Done, cx);
        v.request_close_terminal(other, cx);
        assert_eq!(v.terminals.closing, None);
        assert!(v.terminals.sessions.is_empty());
    });
}

#[test]
fn close_others_asks_once_about_every_agent_in_progress() {
    with_view(|v, cx| {
        let (host, [_, (id, keep)]) = connected(v, cx);
        let working = agent_tab(v, &host, id, Activity::Working, cx);
        let waiting = agent_tab(v, &host, id, Activity::AwaitingReply, cx);
        let done = agent_tab(v, &host, id, Activity::Done, cx);

        v.close_others(WindowRef::Tab(keep), cx);
        // What interrupts nothing is gone at once; the rest waits for the answer.
        assert_eq!(tabs_of(v, id), [keep, working, waiting]);
        assert_eq!(v.terminals.closing, Some(id));
        assert!(host.asked().contains(&Command::Close { tab: done }));

        v.answer_close(CloseAnswer::Accept, cx);
        assert_eq!(tabs_of(v, id), [keep]);
        let asked = host.asked();
        assert!(asked.contains(&Command::Close { tab: working }));
        assert!(asked.contains(&Command::Close { tab: waiting }));
    });
}

#[test]
fn the_diff_slides_and_then_settles() {
    gpui_platform::headless().run(|cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        view.update(cx, |v, cx| {
            assert!(!v.terminals.diff.sliding);
            v.toggle_diff(cx);
            assert!(!v.terminals.diff.open && v.terminals.diff.sliding);
        });
        stop_after(cx, 600, move |cx| {
            assert!(!view.read(cx).terminals.diff.sliding);
        });
    });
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

#[test]
fn the_diff_follows_edits_by_itself_only_while_the_window_is_active() {
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    gpui_platform::headless().run(move |cx| {
        let patch = Edited::default();
        *patch.0.lock().unwrap() = "+one\n";
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        services.navigation = Arc::new(patch.clone());
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        view.update(cx, |v, cx| {
            let (list, [_, (session, _)]) = stored();
            v.adopt_terminals(list, Box::new(FakeHost::default()), cx);
            v.show_terminal(session, cx);
            v.terminals.window_active = true;
            v.watch_git(cx);
        });
        cx.spawn(async move |cx| {
            let executor = cx.background_executor().clone();
            let wait = async |ms| executor.timer(std::time::Duration::from_millis(ms)).await;
            let shown =
                |cx: &gpui::AsyncApp| view.read_with(cx, |v, _| v.terminals.diff.files.clone());
            wait(200).await;
            assert_eq!(shown(cx)[0].added, 1);

            *patch.0.lock().unwrap() = "+one\n+two\n";
            wait(1500).await;
            let second = shown(cx);
            assert_eq!(second[0].added, 2);

            // Nothing changed: what is on screen is left alone.
            wait(1200).await;
            assert!(Arc::ptr_eq(&second, &shown(cx)));

            view.update(cx, |v, _| v.terminals.window_active = false);
            *patch.0.lock().unwrap() = "+one\n+two\n+three\n";
            wait(1500).await;
            assert_eq!(shown(cx)[0].added, 2);
            finished.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert!(done.get(), "the script did not finish");
}

#[test]
fn returning_to_a_terminal_workspace_shows_its_diff_at_once() {
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    gpui_platform::headless().run(move |cx| {
        let patch = Edited::default();
        *patch.0.lock().unwrap() = "+one\n";
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        services.navigation = Arc::new(patch);
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        let (list, [(first, _), (second, _)]) = stored();
        view.update(cx, |v, cx| {
            v.adopt_terminals(list, Box::new(FakeHost::default()), cx);
            v.show_terminal(first, cx);
        });
        cx.spawn(async move |cx| {
            let executor = cx.background_executor().clone();
            let wait = async |ms| executor.timer(std::time::Duration::from_millis(ms)).await;
            wait(200).await;
            view.update(cx, |v, cx| v.show_terminal(second, cx));
            wait(200).await;
            view.update(cx, |v, cx| {
                v.show_terminal(first, cx);
                // Before Git answers again.
                assert!(matches!(v.terminals.diff.status, Some(Ok(()))));
                assert_eq!(v.terminals.diff.files.len(), 1);
            });
            finished.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert!(done.get(), "the script did not finish");
}

#[test]
fn switching_extensions_colors_the_diff_again() {
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    gpui_platform::headless().run(move |cx| {
        let patch = Edited::default();
        *patch.0.lock().unwrap() = "+one\n";
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        services.navigation = Arc::new(patch);
        let colored = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = colored.clone();
        services.highlight = Arc::new(move |_, _| {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            vec![]
        });
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        view.update(cx, |v, cx| {
            let (list, [(first, _), _]) = stored();
            v.adopt_terminals(list, Box::new(FakeHost::default()), cx);
            v.show_terminal(first, cx);
        });
        cx.spawn(async move |cx| {
            let executor = cx.background_executor().clone();
            let wait = async |ms| executor.timer(std::time::Duration::from_millis(ms)).await;
            wait(200).await;
            let before = colored.load(std::sync::atomic::Ordering::SeqCst);
            view.update(cx, |v, cx| v.apply_activation(cx));
            wait(200).await;
            assert!(colored.load(std::sync::atomic::Ordering::SeqCst) > before);
            finished.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert!(done.get(), "the script did not finish");
}

#[test]
fn what_a_ctrl_click_opens_is_underlined_under_the_pointer() {
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    gpui_platform::headless().run(move |cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        let host = view.update(cx, |v, cx| {
            let (host, [_, (session, tab)]) = connected(v, cx);
            v.show_terminal(session, cx);
            let text = "see Cargo.toml:3, missing.rs https://x.dev.";
            let screen = Screen {
                columns: 80,
                rows: 1,
                lines: vec![vec![Run {
                    column: 2,
                    cells: text.len() as u16,
                    text: text.into(),
                    style: Style::default(),
                }]],
                cwd: Some(env!("CARGO_MANIFEST_DIR").into()),
                ..Screen::default()
            };
            host.answer([Update::Screen(tab, Arc::new(screen))]);
            v.poll_terminals(cx);
            let links = &mut v.terminals.links;
            assert_eq!(links.hovered(), None);
            // The URL needs no look at the disk.
            assert_eq!(links.marked(0), std::slice::from_ref(&(31..44)));
            assert!(links.point(Some((0, 31))));
            assert_eq!(links.hovered(), Some((0, 31..44)));
            // Moving along it changes nothing to draw.
            assert!(!links.point(Some((0, 43))));
            assert!(links.point(Some((0, 44))));
            assert_eq!(links.hovered(), None);
            host
        });
        cx.spawn(async move |cx| {
            let executor = cx.background_executor().clone();
            executor.timer(std::time::Duration::from_millis(300)).await;
            view.update(cx, |v, _| {
                let links = &mut v.terminals.links;
                // Colored without the pointer: not the file that is not there.
                links.point(None);
                assert_eq!(links.marked(0), [6..18, 31..44]);
                assert!(links.marked(1).is_empty());
                links.point(Some((0, 6)));
                assert_eq!(links.hovered(), Some((0, 6..18)));
                // A file that is not there, another row, and the pointer gone.
                for elsewhere in [Some((0, 22)), Some((1, 6)), None] {
                    links.point(elsewhere);
                    assert_eq!(links.hovered(), None, "{elsewhere:?}");
                }
            });
            drop(host);
            finished.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert!(done.get(), "the script did not finish");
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

#[test]
fn the_extensions_and_the_commands_stay_the_projects_beside_a_terminal_of_another_workspace() {
    use crate::ui::{Activations, Pending, settings::COLORED, trust::Then};
    use pr00fview_core::domain::{actions::*, activation::*};
    type Stored = Arc<Mutex<Vec<(Option<PathBuf>, Vec<String>, Scope)>>>;
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    gpui_platform::headless().run(move |cx| {
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        services.navigation = Arc::new(NoFiles);
        services.external.actions = [("bun", "bun start"), ("rust-tests", "cargo run")]
            .map(|(id, command)| {
                let action = Action {
                    kind: ActionKind::Run,
                    label: "Dev".into(),
                    command: command.into(),
                    suffixes: vec![".rs".into()],
                    contains: None,
                    in_package: true,
                    project: false,
                };
                (id.into(), vec![action])
            })
            .into();
        // Two installed ones, whose names no language gathers in one entry.
        services.external.names = ["bun", "rust-tests"]
            .map(|id| (id.into(), id.into()))
            .into();
        let activation = |project: &[&str]| Activation {
            // The switches of the coloring are the process's: every test finds them on.
            global: COLORED.map(String::from).into(),
            project: project.iter().map(|id| id.to_string()).collect(),
            ..Default::default()
        };
        let stored = Stored::default();
        let store = stored.clone();
        services.activation = Some(Activations {
            load: Arc::new(move |root| {
                let on: &[&str] = match root == Some(Path::new("/w/web")) {
                    true => &["rust-tests"],
                    false => &["bun"],
                };
                (activation(on), vec![])
            }),
            set: Arc::new(move |root, ids, scope| {
                let root = root.map(Path::to_owned);
                store.lock().unwrap().push((root, ids.to_vec(), scope));
                Ok(())
            }),
        });
        let view = cx.new(|cx| test_view(services, Path::new("/w/api"), vec![], cx));
        let ids = view.update(cx, |v, cx| {
            v.load_activation(cx);
            connected(v, cx).1
        });
        cx.spawn(async move |cx| {
            let executor = cx.background_executor().clone();
            let wait = async || executor.timer(std::time::Duration::from_millis(200)).await;
            let lines = |v: &ReviewView, cx: &App| -> Vec<String> {
                v.offered(cx).into_iter().map(|o| o.line).collect()
            };
            // The list of the panel where one is shown.
            let list_of = |v: &ReviewView, id: &str| {
                let mut listed = v.listed_extensions("").into_iter();
                v.bucket(&listed.find(|e| e.id == id).unwrap())
            };
            // Read in the background, however long that takes.
            while !view.update(cx, |v, _| v.active("bun")) {
                wait().await;
            }
            // A gather of the test's own, so that none still running replaces what is set
            // once it is over. It always finds where Flint runs.
            view.update(cx, |v, cx| {
                v.ext.detections.clear();
                v.load_panel(cx);
            });
            while view.update(cx, |v, _| v.ext.detections.is_empty()) {
                wait().await;
            }
            view.update(cx, |v, cx| {
                // What a gather finds in the project, set before the switch it checks.
                for id in ["bun", "rust-tests"] {
                    v.ext.folders.insert(id.into(), vec![PathBuf::new()]);
                }
                v.show_terminal(ids[1].0, cx);
            });
            // Gives a wrong reload time to happen: a slow machine cannot fail here.
            wait().await;
            view.update(cx, |v, cx| {
                assert!(v.active("bun") && !v.active("rust-tests"));
                assert_eq!(list_of(v, "bun"), Scope::Project);
                assert_eq!(list_of(v, "rust-tests"), Scope::Off);
                // The buttons are of the open project, and so is where they type.
                assert_eq!(lines(v, cx), ["bun start"]);
                let then = Then::Command {
                    folder: "/w/api".into(),
                    line: "bun start".into(),
                };
                assert!(v.trusted_for(then.clone(), cx));
                v.folder_trusted = false;
                assert!(!v.trusted_for(then, cx));
                let Some(Pending::Trust(ask)) = v.discard.take() else {
                    panic!("it did not ask");
                };
                assert_eq!(ask.root, Path::new("/w/api"));
                v.remember_trust(&ask, true, cx);
                assert!(v.folder_trusted);
                let (tab, _) = v.command_tab(Path::new("/w/api"), "bun start", cx).unwrap();
                let id = v.terminals.session_of(tab).unwrap();
                let run = v.terminals.sessions.get(id).unwrap();
                assert_eq!(
                    (run.name.as_str(), run.cwd.as_path()),
                    ("api · run", Path::new("/w/api"))
                );
                v.show_terminal(ids[1].0, cx);
                // What is switched beside it is the project's.
                v.place(vec!["rust-tests".into()], Scope::Project, cx);
                assert!(v.active("rust-tests"));
            });
            while stored.lock().unwrap().is_empty() {
                wait().await;
            }
            assert_eq!(
                *stored.lock().unwrap(),
                [(
                    Some(PathBuf::from("/w/api")),
                    vec!["rust-tests".to_owned()],
                    Scope::Project
                )]
            );
            finished.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
        stop_after(cx, 30_000, |_| {});
    });
    assert!(done.get(), "the script did not finish");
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

#[test]
fn a_terminal_chosen_in_the_panel_is_shown_and_the_panel_stays() {
    with_view(|v, cx| {
        let (_, [(first_id, _), _]) = overview_of_two(v, cx);
        v.show_terminal(first_id, cx);
        assert!(v.terminals.shown && v.nav.shows(Panel::Terminals));
        assert_eq!(v.terminals.selected, Some(first_id));
    });
}

#[test]
fn close_finished_ends_idle_shells_and_leaves_working_agents() {
    with_view(|v, cx| {
        let (host, [(_, first), (second_id, _)]) = overview_of_two(v, cx);
        assert_eq!(v.finished_terminals().len(), 1);

        v.close_finished(cx);

        assert_eq!(host.asked(), [Command::Close { tab: first }]);
        assert!(v.terminals.sessions.get(second_id).is_some());
        assert_eq!(v.terminals.sessions.len(), 1);
        assert!(v.nav.shows(Panel::Terminals));
    });
}

#[test]
fn closing_a_group_takes_two_presses_and_leaves_agents_in_progress() {
    with_view(|v, cx| {
        let (host, [(first_id, first), (second_id, _)]) = overview_of_two(v, cx);
        let group = (false, PathBuf::from("/w/api"));
        let ids = vec![first_id, second_id];

        v.close_group(group.clone(), ids.clone(), cx);
        assert_eq!(host.asked(), []);
        v.close_group(group, ids, cx);

        assert_eq!(host.asked(), [Command::Close { tab: first }]);
        assert!(v.terminals.sessions.get(second_id).is_some());
    });
}

#[test]
fn nothing_is_closed_in_bulk_while_reconnecting() {
    with_view(|v, cx| {
        let (host, _) = overview_of_two(v, cx);
        host.answer([Update::Link(Link::Reconnecting)]);
        v.poll_terminals(cx);
        host.asked();

        v.close_finished(cx);

        assert_eq!(host.asked(), []);
        assert_eq!(v.terminals.sessions.len(), 2);
    });
}

#[test]
fn a_spawned_terminal_is_listed_and_started_while_the_shown_one_stays() {
    with_view(|v, cx| {
        let (host, [(first_id, first), _]) = overview_of_two(v, cx);
        v.show_terminal(first_id, cx);
        host.asked();

        let folder = PathBuf::from("/w/api-worktrees/feat-x");
        host.answer([Update::Spawn {
            folder: folder.clone(),
            name: "feat/x".into(),
            spawner: Some(first),
            agent: None,
        }]);
        v.poll_terminals(cx);

        assert_eq!(v.terminals.selected, Some(first_id));
        assert_eq!(v.terminals.sessions.len(), 3);
        let spawned = v.terminals.sessions.all().last().unwrap();
        assert_eq!(
            v.terminals.sessions.orchestrator(spawned.id),
            Some(first_id)
        );
        // Where the side bar is closed it is part of its orchestrator's session.
        assert!(v.terminal_marks().iter().all(|m| m.id != spawned.id));
        assert_eq!((spawned.name.as_str(), &spawned.cwd), ("feat/x", &folder));
        let tab = spawned.active_tab().id;
        assert_ne!(tab, first);
        assert!(host.asked().contains(&Command::Launch { tab, cwd: folder }));
    });
}

#[test]
fn a_dismissed_worker_loses_its_row_and_the_shown_terminal_stays() {
    with_view(|v, cx| {
        let (host, [(first_id, _), (second_id, second)]) = overview_of_two(v, cx);
        v.show_terminal(first_id, cx);
        host.asked();

        host.answer([Update::Dismiss(second)]);
        v.poll_terminals(cx);

        assert!(v.terminals.sessions.get(second_id).is_none());
        assert_eq!(v.terminals.selected, Some(first_id));
        assert!(host.asked().contains(&Command::Close { tab: second }));
    });
}

#[test]
fn dismissing_a_worker_keeps_the_other_tabs_of_its_row() {
    with_view(|v, cx| {
        let (host, [_, (second_id, second)]) = overview_of_two(v, cx);
        let other = v.terminals.sessions.open_tab(second_id).unwrap();
        host.asked();

        host.answer([Update::Dismiss(second)]);
        v.poll_terminals(cx);

        let tabs = &v.terminals.sessions.get(second_id).unwrap().tabs;
        assert_eq!(tabs.iter().map(|t| t.id).collect::<Vec<_>>(), [other]);
        assert!(!host.asked().contains(&Command::Close { tab: other }));
    });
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

#[test]
fn an_orchestrator_says_how_its_workers_are_apart_from_those_that_wait() {
    with_view(|v, cx| {
        crate::language::Language::English.select();
        let (_, orchestrator, worker) = with_workers(v, cx);

        let said = v.worker_summaries();

        assert_eq!(said.len(), 1);
        assert_eq!(
            said[&orchestrator],
            [
                ("1 needs you".to_owned(), true),
                ("1 done".to_owned(), false)
            ]
        );
        assert!(!said.contains_key(&worker));
    });
}

#[test]
fn a_click_anywhere_on_a_shown_orchestrator_collapses_its_workers() {
    with_view(|v, cx| {
        let (_, orchestrator, worker) = with_workers(v, cx);
        v.show_terminal(worker, cx);
        let folded = |v: &crate::ui::ReviewView| v.terminals.sessions.is_folded(orchestrator);

        // The first click only goes to it.
        assert!(!v.row_click_folds(orchestrator));
        v.show_terminal(orchestrator, cx);
        v.click_row_fold(orchestrator, cx);
        assert!(folded(v));
        v.click_row_fold(orchestrator, cx);
        assert!(!folded(v));
        // A terminal that spawned nobody has nothing to collapse.
        v.show_terminal(worker, cx);
        assert!(!v.row_click_folds(worker));
    });
}

#[test]
fn the_closed_side_bar_has_one_initial_per_session_not_per_agent() {
    with_view(|v, cx| {
        crate::language::Language::English.select();
        let (_, orchestrator, worker) = with_workers(v, cx);
        v.show_terminal(orchestrator, cx);
        let amber = crate::ui::theme::ink::amber();

        for collapsed in [false, true] {
            if collapsed {
                v.toggle_workers(orchestrator, cx);
            }
            let marks = v.terminal_marks();
            assert_eq!(marks.len(), 1);
            assert_eq!(marks[0].id, orchestrator);
            assert_eq!(marks[0].name, "api — 1 needs you · 1 done");
            // It signals a worker that waits, listed or not.
            assert_eq!(marks[0].attention, Some(amber));
        }

        // A worker on screen lights the initial of its session, which asks for nothing.
        v.show_terminal(worker, cx);
        let marks = v.terminal_marks();
        assert_eq!((marks.len(), marks[0].selected), (1, true));
        assert_eq!(marks[0].attention, None);
    });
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

#[test]
fn a_task_shows_how_the_worker_on_its_branch_is() {
    use crate::ui::terminals::TaskRow;
    use pr00fview_core::domain::task_list::{TaskList, TaskState};
    with_view(|v, cx| {
        with_workers(v, cx);
        let project = PathBuf::from("/w/api");
        let mut list = TaskList::default();
        list.add("old", Some("0"), None);
        list.finish(1);
        list.add("waits", Some("1"), Some("feat/x"));
        list.add("nobody", Some("1"), Some("main"));
        // The worker that waits for an answer is in /w/web, a plain shell in /w/api.
        let places = [
            at("/w/api", "/w/web", "feat/x"),
            at("/w/api", "/w/plain", "main"),
        ];
        v.assume_tasks(&places, &project, list);
        v.terminals.sessions.create(Path::new("/w/plain"));

        let task = |id, title: &str, state| TaskRow::Task {
            id,
            title: title.into(),
            state,
            running: None,
        };
        assert_eq!(
            v.task_rows(&project),
            [
                TaskRow::Batch("1".into()),
                task(2, "waits", TaskState::NeedsYou),
                task(3, "nobody", TaskState::Pending),
            ]
        );
        assert_eq!(v.task_rows(Path::new("/w/web")), []);
    });
}

#[test]
fn a_batch_disappears_only_when_complete_and_returns_with_new_work() {
    use crate::ui::terminals::TaskRow;
    use pr00fview_core::domain::task_list::{TaskList, TaskState};
    with_view(|v, _| {
        let project = Path::new("/w/api");
        let mut list = TaskList::default();
        list.add("first", Some("A"), None);
        list.add("second", Some("A"), Some("feat/x"));
        assert!(list.finish(1).is_some());
        assert!(list.report("feat/x"));
        v.assume_tasks(&[], project, list.clone());
        assert!(matches!(
            v.task_rows(project).as_slice(),
            [
                TaskRow::Batch(_),
                TaskRow::Task {
                    state: TaskState::Done,
                    ..
                },
                TaskRow::Task {
                    state: TaskState::Reported,
                    ..
                },
            ]
        ));

        assert!(list.finish(2).is_some());
        v.assume_tasks(&[], project, list.clone());
        assert!(v.task_rows(project).is_empty());

        list.add("another", Some("A"), None);
        v.assume_tasks(&[], project, list);
        let rows = v.task_rows(project);
        assert_eq!(rows[0], TaskRow::Batch("A".into()));
        assert_eq!(rows.len(), 4);
    });
}

fn one_task(_: &Path) -> io::Result<pr00fview_core::domain::task_list::TaskList> {
    static READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    // Readable once, then never.
    if READS.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
        let mut list = pr00fview_core::domain::task_list::TaskList::default();
        list.add("kept", Some("1"), None);
        return Ok(list);
    }
    Err(io::ErrorKind::PermissionDenied.into())
}

#[test]
fn an_unreadable_task_list_keeps_what_was_read_and_says_so_once() {
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    gpui_platform::headless().run(move |cx| {
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        services.tasks = one_task;
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        let project = PathBuf::from("/w/api");
        view.update(cx, |v, cx| {
            let places = [at("/w/api", "/w/api", "main")];
            v.assume_tasks(&places, &project, Default::default());
            v.load_tasks(cx);
        });
        cx.spawn(async move |cx| {
            let executor = cx.background_executor().clone();
            let wait = async || executor.timer(std::time::Duration::from_millis(20)).await;
            let rows = |v: &ReviewView| v.task_rows(Path::new("/w/api")).len();
            while view.update(cx, |v, _| rows(v)) == 0 {
                wait().await;
            }
            view.update(cx, |v, cx| v.load_tasks(cx));
            while view.update(cx, |v, _| v.notice.is_none()) {
                wait().await;
            }
            view.update(cx, |v, cx| {
                assert_eq!(rows(v), 2);
                v.notice = None;
                v.load_tasks(cx);
            });
            // Gives the next read time to happen: a slow machine cannot fail here.
            executor.timer(std::time::Duration::from_millis(200)).await;
            view.read_with(cx, |v, _| {
                assert_eq!(v.notice, None);
                assert_eq!(rows(v), 2);
            });
            finished.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
        stop_after(cx, 30_000, |_| {});
    });
    assert!(done.get(), "the script did not finish");
}

/// A repository whose worktrees cannot be listed while `.0` is set.
#[derive(Default)]
struct Failing(std::sync::atomic::AtomicBool);

mod failing_worktrees {
    use super::{Failing, Path, PathBuf, io};
    use pr00fview_core::ports::worktree::*;

    impl Worktrees for Failing {
        fn list(&self, _: &Path) -> io::Result<Vec<Worktree>> {
            if self.0.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(io::Error::other("bad config"));
            }
            Ok(vec![Worktree {
                folder: "/w/api".into(),
                branch: Some("refs/heads/main".into()),
                main: true,
                ..Default::default()
            }])
        }
        fn starts(&self, _: &Path) -> io::Result<Vec<String>> {
            unimplemented!()
        }
        fn plan(&self, _: &Path, _: &str, _: Option<&str>) -> Result<Plan, CreateError> {
            unimplemented!()
        }
        fn create(&self, _: &Path, _: &Plan, _: bool) -> Result<Option<String>, CreateError> {
            unimplemented!()
        }
        fn undo(&self, _: &Path, _: &Left) -> Result<(), RemoveError> {
            unimplemented!()
        }
        fn loss(&self, _: &Path, _: &Path) -> Result<Loss, RemoveError> {
            unimplemented!()
        }
        fn remove(&self, _: &Path, _: &Path, _: &Loss) -> Result<(), RemoveError> {
            unimplemented!()
        }
        fn merged(&self, _: &Path, _: &str) -> io::Result<bool> {
            unimplemented!()
        }
        fn unwatched(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
            unimplemented!()
        }
        fn private_files(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
            unimplemented!()
        }
        fn copy(&self, _: &Path, _: &Path, _: &Path) -> io::Result<()> {
            unimplemented!()
        }
    }
}

#[test]
fn a_failed_worktree_listing_keeps_the_places_and_is_said_once() {
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    gpui_platform::headless().run(move |cx| {
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let repository = Arc::new(Failing::default());
        services.worktrees = repository.clone();
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        view.update(cx, |v, cx| {
            v.adopt_terminals(SavedList::default(), Box::new(FakeHost::default()), cx);
            v.terminals.sessions.create(Path::new("/w/api"));
            v.place_terminals(cx);
        });
        cx.spawn(async move |cx| {
            let executor = cx.background_executor().clone();
            let wait = async || executor.timer(std::time::Duration::from_millis(20)).await;
            let api = Path::new("/w/api");
            while view.update(cx, |v, _| v.place_of(api).is_none()) {
                wait().await;
            }
            let read = view.update(cx, |v, cx| {
                repository
                    .0
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                v.place_terminals(cx);
                v.place_of(api).cloned()
            });
            while view.update(cx, |v, _| v.notice.is_none()) {
                wait().await;
            }
            view.update(cx, |v, cx| {
                assert_eq!(v.place_of(api).cloned(), read);
                v.notice = None;
                v.place_terminals(cx);
            });
            // Gives the next read time to happen: a slow machine cannot fail here.
            executor.timer(std::time::Duration::from_millis(200)).await;
            view.read_with(cx, |v, _| assert_eq!(v.notice, None));
            finished.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
        stop_after(cx, 30_000, |_| {});
    });
    assert!(done.get(), "the script did not finish");
}

#[test]
fn a_command_written_in_the_view_is_sent_approved_with_its_category() {
    with_view(|v, cx| {
        let (host, _) = connected(v, cx);
        v.terminals.command_form = Some(Kind::Build);
        // Both are needed.
        v.terminals
            .command_name
            .update(cx, |input, cx| input.reset("docs", cx));
        assert!(!v.add_written_command(cx));
        v.terminals
            .command_line
            .update(cx, |input, cx| input.reset(" make docs ", cx));
        host.asked();
        assert!(v.add_written_command(cx));
        assert_eq!(v.terminals.command_form, None);
        assert_eq!(
            host.asked(),
            [Command::Commands(CommandAction::Add {
                folder: "terminals".into(),
                label: "docs".into(),
                command: "make docs".into(),
                kind: Kind::Build,
            })]
        );
    });
}

#[test]
fn a_hidden_extension_command_is_remembered_for_its_project() {
    with_view(|v, cx| {
        let key = "rust-tests\t\tcargo test";
        let root = v.root.clone().unwrap();
        v.toggle_command(key, cx);
        assert!(settings::command_hidden(&root, key));
        assert!(!settings::command_hidden(Path::new("/other"), key));
        v.toggle_command(key, cx);
        assert!(!settings::command_hidden(&root, key));
    });
}

#[test]
fn a_pinned_command_is_remembered_for_its_project_and_apart_from_hidden_ones() {
    with_view(|v, cx| {
        let key = "rust-tests\t\tcargo test";
        let root = v.root.clone().unwrap();
        v.toggle_command_pin(key, cx);
        assert!(settings::command_pinned(&root, key));
        assert!(!settings::command_pinned(Path::new("/other"), key));
        assert!(!settings::command_hidden(&root, key));
        v.toggle_command_pin(key, cx);
        assert!(!settings::command_pinned(&root, key));
    });
}

#[test]
fn a_declared_command_takes_its_button_only_once_the_user_approved_what_is_shown() {
    with_view(|v, cx| {
        let (host, _) = connected(v, cx);
        let mut entry = CommandEntry {
            declaration: Declaration {
                allow_args: false,
                args: Vec::new(),
                id: 1,
                folder: "terminals".into(),
                label: "test".into(),
                command: "make test".into(),
                overrides: true,
                kind: Kind::Test,
                approved: false,
                longest: None,
                last: None,
            },
            run: None,
            log: None,
            tabs: None,
        };
        let told = |v: &mut ReviewView, entry: &CommandEntry, cx: &mut Context<ReviewView>| {
            host.answer([Update::Commands(vec![entry.clone()], Limit::default())]);
            v.poll_terminals(cx);
        };
        told(v, &entry, cx);
        assert_eq!(v.declared_for(Kind::Test), [] as [&CommandEntry; 0]);
        // Yolo takes it as approved, while the service says it is on.
        host.answer([Update::Yolo(true)]);
        v.poll_terminals(cx);
        assert_eq!(v.declared_for(Kind::Test), [&entry]);
        host.answer([Update::Yolo(false)]);
        v.poll_terminals(cx);
        assert_eq!(v.declared_for(Kind::Test), [] as [&CommandEntry; 0]);
        v.approve_command(&entry.declaration, cx);
        assert_eq!(
            host.asked(),
            [Command::Commands(CommandAction::Approve {
                folder: "terminals".into(),
                label: "test".into(),
                command: "make test".into(),
                overrides: true,
                kind: Kind::Test,
            })]
        );
        entry.declaration.approved = true;
        told(v, &entry, cx);
        assert_eq!(v.declared_for(Kind::Test), [&entry]);
        assert_eq!(v.declared_for(Kind::Build), [] as [&CommandEntry; 0]);
        // Another folder's command is not this project's button.
        entry.declaration.folder = "/elsewhere".into();
        told(v, &entry, cx);
        assert_eq!(v.declared_for(Kind::Test), [] as [&CommandEntry; 0]);
        entry.declaration.folder = "terminals".into();
        told(v, &entry, cx);
        crate::ui::ai::set_stored("commands=off");
        assert_eq!(v.declared_for(Kind::Test), [] as [&CommandEntry; 0]);
        crate::ui::ai::set_stored("agents=off");
        assert_eq!(v.declared_for(Kind::Test), [] as [&CommandEntry; 0]);
        crate::ui::ai::set_stored("");
    });
}

/// The two stored workspaces, the second one a worker of the first, which is on screen.
fn with_one_worker(
    v: &mut ReviewView,
    cx: &mut Context<ReviewView>,
) -> (FakeHost, [(u64, u64); 2]) {
    let (host, ids) = connected(v, cx);
    v.terminals.sessions.set_spawner(ids[1].0, ids[0].1);
    v.show_terminal(ids[0].0, cx);
    host.asked();
    (host, ids)
}

#[test]
fn alt_and_a_number_show_a_workers_terminal_from_its_orchestrator() {
    gpui_platform::headless().run(|cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let open = cx.open_window(Default::default(), |_, cx| {
            cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx))
        });
        cx.spawn(async move |cx| {
            let window = open.await.expect("window");
            window
                .update(cx, |v, window, cx| {
                    let (host, [(main, first), (worker, second)]) = with_one_worker(v, cx);
                    let mut press = |v: &mut ReviewView, keys: &'static str| {
                        let stroke = gpui::Keystroke::parse(keys).expect("keystroke");
                        assert!(v.window_keystroke(&stroke, window, cx), "{keys}");
                    };
                    let shown = |v: &ReviewView| {
                        let tab = v.terminals.current_tab().expect("tab").id;
                        (v.terminals.selected, tab)
                    };

                    press(v, "alt-2");
                    assert_eq!(shown(v), (Some(worker), second));
                    assert!(host.asked().contains(&Command::Show(Some(second))));
                    // The bar stays the same from a worker, so the numbers do not move.
                    press(v, "alt-1");
                    assert_eq!(shown(v), (Some(main), first));
                    press(v, "alt-left");
                    assert_eq!(shown(v), (Some(worker), second));
                    // A tab never moves into another session.
                    press(v, "alt-shift-1");
                    assert_eq!(tabs_of(v, main), [first]);
                    assert_eq!(tabs_of(v, worker), [second]);
                })
                .expect("view");
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#[test]
fn each_entry_of_a_bar_with_workers_names_its_branch_or_worker() {
    with_view(|v, cx| {
        let (_, [(main, first), (worker, second)]) = connected(v, cx);
        v.show_terminal(main, cx);
        v.selector.trees = vec![pr00fview_core::ports::worktree::Worktree {
            folder: "/w/api".into(),
            branch: Some("refs/heads/develop".into()),
            ..Default::default()
        }];
        // Alone, a session is named as before.
        assert_eq!(v.bar_tabs(), [(main, first)]);
        assert_eq!(v.bar_label(main, first), "Terminal");

        v.terminals.sessions.set_spawner(worker, first);
        v.terminals.sessions.rename(worker, "feat/x");
        assert_eq!(v.bar_tabs(), [(main, first), (worker, second)]);
        assert_eq!(v.bar_label(main, first), "develop");
        assert_eq!(v.bar_label(worker, second), "feat/x");

        let third = v.terminals.sessions.open_tab(worker).unwrap();
        v.terminals.sessions.rename_tab(third, "tests");
        assert_eq!(v.bar_label(worker, second), "feat/x · 1");
        assert_eq!(v.bar_label(worker, third), "feat/x · tests");
    });
}

#[test]
fn closing_a_workers_terminal_from_the_bar_asks_as_its_row_does() {
    with_view(|v, cx| {
        let (host, [(main, first), (worker, second)]) = with_one_worker(v, cx);

        v.close_tab(second, cx);

        assert_eq!(v.terminals.closing, Some(worker));
        assert!(v.terminals.closing_tabs.is_empty());
        assert!(v.terminals.sessions.tab(second).is_some());
        assert_eq!(host.asked(), []);
        v.answer_close(CloseAnswer::Cancel, cx);

        // «Close others» stays within the session of the tab it was asked on.
        v.close_others(WindowRef::Tab(first), cx);
        assert!(v.terminals.sessions.get(worker).is_some());
        assert_eq!(v.terminals.selected, Some(main));
        assert_eq!(v.terminals.closing, None);
    });
}

#[test]
fn dragging_a_tab_on_a_bar_with_workers_reorders_it_within_its_own_session() {
    with_view(|v, cx| {
        let (_, [(main, first), (worker, second)]) = with_one_worker(v, cx);
        let third = v.terminals.sessions.open_tab(worker).unwrap();
        v.show_terminal(main, cx);

        // The worker's tabs are on the bar while the orchestrator is shown.
        v.drop_tab_window(third, second, cx);
        assert_eq!(tabs_of(v, worker), [third, second]);

        // None moves into another session.
        v.drop_tab_window(second, first, cx);
        v.drop_tab_window(first, third, cx);
        assert_eq!(tabs_of(v, main), [first]);
        assert_eq!(tabs_of(v, worker), [third, second]);
        assert_eq!(v.terminals.selected, Some(main));
    });
}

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

#[test]
fn the_explorer_lists_the_files_of_a_workers_worktree() {
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    gpui_platform::headless().run(move |cx| {
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        services.navigation = Arc::new(Listed);
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        view.update(cx, |v, cx| {
            let (_, [(main, first), _]) = connected(v, cx);
            let tree = |folder: &str| pr00fview_core::ports::worktree::Worktree {
                folder: folder.into(),
                ..Default::default()
            };
            v.root = Some("/w/api".into());
            v.selector.trees = vec![tree("/w/api"), tree("/w/web")];
            v.selector.here = Some(0);
            v.nav.panel = Some(Panel::Files);
            v.show_terminal(main, cx);
            assert_eq!(v.nav.other_listing(), None);
            // The worker's terminal was opened in a folder of its worktree.
            let below = v.terminals.sessions.create(Path::new("/w/web/crates/app"));
            v.terminals.sessions.set_spawner(below, first);
            let tab = v.terminals.sessions.get(below).unwrap().tabs[0].id;
            v.select_tab_of(tab, cx);
        });
        cx.spawn(async move |cx| {
            let executor = cx.background_executor().clone();
            while view.read_with(cx, |v, _| v.nav.other_listing().is_none()) {
                executor.timer(std::time::Duration::from_millis(20)).await;
            }
            view.read_with(cx, |v, _| {
                let (folder, files) = v.nav.other_listing().expect("listing");
                assert_eq!(folder, Path::new("/w/web"));
                assert_eq!(files, [PathBuf::from("src/lib.rs")]);
            });
            finished.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
        stop_after(cx, 30_000, |_| {});
    });
    assert!(done.get(), "the script did not finish");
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

#[test]
fn the_diffs_of_the_session_are_preloaded_refreshed_and_dropped_with_their_terminals() {
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    gpui_platform::headless().run(move |cx| {
        let patches = Folders::default();
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        services.navigation = Arc::new(patches.clone());
        let prepared = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = prepared.clone();
        services.highlight = Arc::new(move |_, _| {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            vec![]
        });
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        let host = FakeHost::default();
        let (list, [(first, tab), _]) = stored();
        let worker = PathBuf::from("/w/api-worktrees/feat-x");
        let spawned = view.update(cx, |v, cx| {
            v.adopt_terminals(list, Box::new(host.clone()), cx);
            v.show_terminal(first, cx);
            host.answer([Update::Spawn {
                folder: worker.clone(),
                name: "feat/x".into(),
                spawner: Some(tab),
                agent: None,
            }]);
            v.poll_terminals(cx);
            v.terminals.window_active = true;
            v.watch_git(cx);
            v.terminals.sessions.all().last().unwrap().id
        });
        cx.spawn(async move |cx| {
            let executor = cx.background_executor().clone();
            let wait = async |ms| executor.timer(std::time::Duration::from_millis(ms)).await;
            let asked = || prepared.load(std::sync::atomic::Ordering::SeqCst);
            // The worker's folder is read without ever being on screen.
            wait(1500).await;
            let preloaded = asked();
            view.update(cx, |v, cx| {
                v.show_terminal(spawned, cx);
                assert!(matches!(v.terminals.diff.status, Some(Ok(()))));
                assert_eq!(v.terminals.diff.files[0].added, 1);
            });
            // Unchanged folders are not prepared again, on screen or off it.
            wait(2500).await;
            assert_eq!(asked(), preloaded);

            // The one off screen changes: it is current before it is asked for.
            patches
                .0
                .lock()
                .unwrap()
                .insert("/w/api".into(), "+one\n+two\n");
            wait(1500).await;
            view.update(cx, |v, cx| {
                v.show_terminal(first, cx);
                assert_eq!(v.terminals.diff.files[0].added, 2);
                v.close_terminal(spawned, cx);
                assert!(!v.terminals.diff.keeps(&worker));
            });
            finished.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert!(done.get(), "the script did not finish");
}

#[test]
fn the_panel_beside_the_terminal_keeps_the_chosen_view_and_lists_the_tasks() {
    use crate::ui::settings;
    use pr00fview_core::domain::task_list::TaskList;
    with_view(|v, cx| {
        let (_, first, second) = with_workers(v, cx);
        let project = PathBuf::from("/w/api");
        let mut list = TaskList::default();
        list.add("waits", Some("1"), None);
        v.assume_tasks(&[at("/w/api", "/w/api", "main")], &project, list);
        v.show_terminal(first, cx);
        assert!(!v.tasks_view());

        v.choose_beside_view(settings::BesideView::Tasks, cx);
        v.show_terminal(second, cx);
        assert!(v.tasks_view());

        v.show_change_beside(0, cx);
        assert_eq!(settings::beside_view(), settings::BesideView::Diff);
        assert!(!v.tasks_view());

        // What was left on the commands is now on the tasks that hold them.
        settings::set_beside_view(Some("commands"));
        assert_eq!(v.beside_view(), settings::BesideView::Tasks);

        crate::ui::load_preferences(|name| match name {
            settings::BESIDE_VIEW => Ok("tasks".into()),
            _ => Err(io::ErrorKind::NotFound.into()),
        });
        assert!(v.tasks_view());
    });
}

#[test]
fn the_sessions_show_in_their_panel_unless_chosen_otherwise() {
    use crate::ui::preferences_view::{Setting, found_settings};
    use crate::ui::settings::{self, SessionsView};
    with_view(|v, cx| {
        let load = |stored: Option<&'static str>| {
            crate::ui::load_preferences(move |name| match (name, stored) {
                (settings::SESSIONS_VIEW, Some(code)) => Ok(code.into()),
                _ => Err(io::ErrorKind::NotFound.into()),
            });
            let chosen = settings::sessions_view();
            (chosen.has_panel(), chosen.has_list())
        };
        assert_eq!(load(None), (true, false));
        assert_eq!(load(Some("unknown")), (true, false));
        assert_eq!(load(Some("list")), (false, true));
        assert_eq!(load(Some("both\n")), (true, true));

        v.choose_sessions_view(SessionsView::List, cx);
        assert_eq!(settings::sessions_view(), SessionsView::List);
        let stored = v.unsaved.get(settings::SESSIONS_VIEW);
        assert_eq!(stored.map(String::as_str), Some("list"));
        assert!(found_settings("sessions").contains(&Setting::SessionsView));
    });
}

#[test]
fn a_session_is_renamed_where_its_row_is_on_screen() {
    use crate::ui::settings::{self, SessionsView};
    with_view(|v, _| {
        v.nav.show_files();
        v.show_session_rows();
        assert!(v.nav.shows(Panel::Terminals));

        settings::set_sessions_view(Some(SessionsView::Both.code()));
        v.nav.show_files();
        v.show_session_rows();
        assert!(v.nav.shows(Panel::Files));
    });
}

#[test]
fn a_task_lists_the_commands_below_the_agents_on_its_branch() {
    use crate::ui::terminals::TaskRow;
    use pr00fview_core::domain::task_list::TaskList;
    with_view(|v, cx| {
        let (host, ids) = connected(v, cx);
        let tab = agent_tab(v, &host, ids[1].0, Activity::Working, cx);
        let project = PathBuf::from("/w/api");
        let mut list = TaskList::default();
        list.add("builds", Some("1"), Some("feat/x"));
        v.assume_tasks(&[at("/w/api", "/w/web", "feat/x")], &project, list);
        let running = |v: &ReviewView| match &v.task_rows(&project)[1] {
            TaskRow::Task { running, .. } => running.clone(),
            row => panic!("{row:?}"),
        };
        assert_eq!(running(v), None);

        // Nothing is asked from a window that is not in front, or with no list on screen.
        v.nav.show_files();
        host.asked();
        v.terminals.window_active = false;
        v.ask_processes();
        v.terminals.window_active = true;
        v.ask_processes();
        assert_eq!(host.asked(), []);

        v.show_terminal(ids[1].0, cx);
        v.terminals.diff.open = true;
        v.choose_beside_view(crate::ui::settings::BesideView::Tasks, cx);
        v.terminals.window_active = false;
        host.asked();
        v.ask_processes();
        assert_eq!(host.asked(), []);
        v.terminals.window_active = true;
        host.asked();
        v.ask_processes();
        assert_eq!(host.asked(), [Command::Processes(vec![ids[1].1, tab])]);
        let process = |depth, command: &str| Process {
            depth,
            command: command.into(),
            elapsed: Default::default(),
            cpu: Default::default(),
        };
        let found = Processes::Running {
            list: vec![process(0, "make test"), process(1, "flint test")],
            helpers: 2,
            more: 0,
        };
        let answer = |found: &Processes| {
            host.answer([Update::Processes(vec![
                (ids[1].1, Processes::NoAgent),
                (tab, found.clone()),
            ])]);
        };
        answer(&found);
        assert!(v.poll_terminals(cx));
        let told = running(v).unwrap();
        assert_eq!((told.commands(), told.list.len()), (1, 2));

        // The window on screen is its worker's, which unfolded it.
        assert_eq!(v.task_focus(&project, 1), (true, true));
        v.toggle_task((project.clone(), 1), cx);

        // Times nobody sees do not redraw the window; what is on screen does.
        let mut later = found.clone();
        if let Processes::Running { list, .. } = &mut later {
            list[0].cpu = Duration::from_secs(1);
            list[0].elapsed = Duration::from_secs(2);
        }
        answer(&later);
        assert!(!v.poll_terminals(cx));
        assert_eq!(running(v).unwrap().list[0].elapsed, Duration::from_secs(2));
        v.toggle_task((project.clone(), 1), cx);
        answer(&found);
        assert!(v.poll_terminals(cx));
        answer(&found);
        assert!(!v.poll_terminals(cx));
        answer(&Processes::NoAgent);
        assert!(v.poll_terminals(cx));
    });
}

#[test]
fn a_command_that_ends_is_marked_and_running_from_the_view_opens_no_list() {
    use crate::ui::{commands::Mark, settings::BesideView};
    with_view(|v, cx| {
        let (host, ids) = connected(v, cx);
        let mut entry = CommandEntry {
            declaration: Declaration {
                allow_args: false,
                args: Vec::new(),
                id: 1,
                folder: "terminals".into(),
                label: "test".into(),
                command: "make test".into(),
                overrides: false,
                kind: Kind::Test,
                approved: true,
                longest: None,
                last: None,
            },
            run: Some(Progress {
                running: true,
                elapsed: Default::default(),
                overdue: false,
                cpu: None,
            }),
            log: None,
            tabs: None,
        };
        let told = |v: &mut ReviewView, entry: &CommandEntry, cx: &mut Context<ReviewView>| {
            host.answer([Update::Commands(vec![entry.clone()], Limit::default())]);
            v.poll_terminals(cx);
        };
        told(v, &entry, cx);
        assert_eq!(v.footer_mark(Kind::Test), Some(Mark::Running));
        assert_eq!(v.footer_mark(Kind::Build), None);
        entry.run = None;
        entry.declaration.last = Some(Outcome::Failed(Some(2), Default::default()));
        told(v, &entry, cx);
        assert_eq!(v.footer_mark(Kind::Test), Some(Mark::Failed));

        v.show_terminal(ids[0].0, cx);
        v.terminals.diff.open = true;
        v.choose_beside_view(BesideView::Tasks, cx);
        v.run_declared("terminals".into(), "test".into(), cx);
        assert!(!v.terminals.commands_open);
    });
}

#[test]
fn an_integrated_default_opens_no_shell_and_takes_no_keys() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        v.adopt_terminals(SavedList::default(), Box::new(host.clone()), cx);
        crate::ui::load_preferences(|name| match name {
            "default-agent" => Ok("opencode-acp".into()),
            _ => Err(io::ErrorKind::NotFound.into()),
        });
        let id = v.add_terminal(cx);
        let tab = v.terminals.sessions.get(id).unwrap().active_tab().id;
        let asked = host.asked();
        assert!(asked.iter().any(|c| matches!(
            c,
            Command::Agent(AgentCommand::Start { tab: started, .. }) if *started == tab
        )));
        assert!(
            !asked
                .iter()
                .any(|c| matches!(c, Command::Launch { .. } | Command::Paste(_))),
            "{asked:?}"
        );
        // It stays an agent's tab after a restart of the window.
        assert!(v.terminals.saved.sessions.is_integrated(tab));
        host.answer([
            Update::Link(Link::Connected),
            Update::State(tab, TabState::Live),
        ]);
        v.poll_terminals(cx);
        assert!(!v.terminals.writable());
        // Asked for again, it is started again as an agent.
        v.launch(id, tab);
        assert!(matches!(
            host.asked().as_slice(),
            [Command::Agent(AgentCommand::Start { .. })]
        ));
    });
}

#[test]
fn integrated_defaults_keep_the_agent_when_restarted_without_a_shell() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        v.adopt_terminals(SavedList::default(), Box::new(host.clone()), cx);
        for (id, agent) in [
            ("claude-acp", Agent::ClaudeCode),
            ("codex-acp", Agent::Codex),
            ("agy-acp", Agent::Antigravity),
            ("pi-acp", Agent::Pi),
        ] {
            crate::ui::ai::set_default_agent(id);
            let session = v.add_terminal(cx);
            let tab = v.terminals.sessions.get(session).unwrap().active_tab().id;
            assert_eq!(
                v.terminals.saved.sessions.integrated_agent(tab),
                Some(agent)
            );
            assert!(v.tab_mark(tab).hint.starts_with(agent.name()));
            crate::ui::ai::set_default_agent("");
            v.launch(session, tab);
            let asked = host.asked();
            assert!(
                !asked
                    .iter()
                    .any(|c| matches!(c, Command::Launch { .. } | Command::Paste(_)))
            );
            assert_eq!(asked.iter().filter(|c| matches!(c,
                Command::Agent(AgentCommand::StartProfile {tab: t, agent: a, first: None, ..})
                if *t == tab && *a == agent
            )).count(), 2);
        }
    });
}

#[test]
fn an_integrated_tab_falls_back_to_a_shell_when_it_cannot_or_may_not_have_its_agent() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        v.adopt_terminals(SavedList::default(), Box::new(host.clone()), cx);
        let load = |ai: &'static str| {
            crate::ui::load_preferences(move |name| match name {
                "default-agent" => Ok("opencode-acp".into()),
                "ai" => Ok(ai.into()),
                _ => Err(io::ErrorKind::NotFound.into()),
            });
        };
        let launched = |tab| {
            let asked = host.asked();
            let shell = |c: &Command| matches!(c, Command::Launch { tab: t, .. } if *t == tab);
            assert!(asked.iter().any(shell), "{asked:?}");
            assert!(
                !asked.iter().any(|c| matches!(c, Command::Agent(_))),
                "{asked:?}"
            );
        };
        load("");
        let id = v.add_terminal(cx);
        let tab = v.terminals.sessions.get(id).unwrap().active_tab().id;
        host.asked();
        let why = "opencode could not start";
        host.answer([Update::Failed(Fault::AgentNotStarted {
            tab,
            why: why.into(),
        })]);
        v.poll_terminals(cx);
        launched(tab);
        assert!(!v.terminals.saved.sessions.is_integrated(tab));
        assert!(matches!(&v.terminals.problem, Some(Fault::Service(shown)) if shown == why));

        // A stored agent's tab, started again with AI agents off.
        let id = v.add_terminal(cx);
        let tab = v.terminals.sessions.get(id).unwrap().active_tab().id;
        host.asked();
        load("agents=off");
        v.launch(id, tab);
        launched(tab);
    });
}

#[test]
fn notes_are_not_offered_to_an_integrated_agent() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        v.adopt_terminals(SavedList::default(), Box::new(host.clone()), cx);
        crate::ui::load_preferences(|name| match name {
            "default-agent" => Ok("opencode-acp".into()),
            _ => Err(io::ErrorKind::NotFound.into()),
        });
        let id = v.add_terminal(cx);
        let tab = v.terminals.sessions.get(id).unwrap().active_tab().id;
        host.answer([Update::Agent(
            tab,
            Some(Presence {
                agent: Agent::OpenCode,
                activity: None,
            }),
        )]);
        v.poll_terminals(cx);
        assert!(v.note_agents(Path::new("/w")).is_empty());
    });
}

#[test]
fn a_conversation_is_drawn_and_a_prompt_is_sent_only_when_the_agent_can_take_it() {
    let host = FakeHost::default();
    let asked = host.clone();
    let prompts = move || {
        let found = asked.asked().into_iter().filter_map(|c| match c {
            Command::Agent(AgentCommand::Prompt { text, .. }) => Some(text),
            _ => None,
        });
        found.collect::<Vec<_>>()
    };
    let conversation = |phase, asks| {
        Arc::new(Conversation {
            entries: vec![
                Entry::Prompt("go".into()),
                Entry::Message {
                    id: "m".into(),
                    text: "Working on it".into(),
                },
                Entry::Tool {
                    id: "t".into(),
                    title: "write /w/notes".into(),
                    state: ToolState::Running,
                    since: 0,
                    took: None,
                },
                Entry::Notice("Stopped".into()),
            ],
            phase,
            asks,
            ..Conversation::default()
        })
    };
    let ask = Ask {
        id: 1,
        questions: Vec::new(),
        title: "write /w/notes".into(),
        choices: vec![Choice {
            id: "once".into(),
            name: "Allow once".into(),
            allows: true,
            lasting: false,
        }],
    };
    let again = ask.clone();
    let answers = host.clone();
    gpui_platform::headless().run(move |cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let open = cx.open_window(Default::default(), move |_, cx| {
            cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx))
        });
        cx.spawn(async move |cx| {
            let window = open.await.expect("window");
            let tab = window
                .update(cx, |v, w, cx| {
                    v.adopt_terminals(SavedList::default(), Box::new(answers.clone()), cx);
                    let id = v.add_terminal(cx);
                    v.open_terminal(id, w, cx);
                    v.open_tab_with(Some(Starter::Integrated(Agent::OpenCode)), w, cx);
                    v.terminals.current_tab().unwrap().id
                })
                .unwrap();
            answers.answer([
                Update::Link(Link::Connected),
                Update::State(tab, TabState::Live),
                Update::Conversation(tab, conversation(Phase::Working, vec![ask])),
            ]);
            window.update(cx, |v, _, cx| v.poll_terminals(cx)).unwrap();
            // Drawn with its question, then the keys are in the prompt.
            gpui::AnyWindowHandle::from(window)
                .update(cx, |_, w, cx| {
                    w.refresh();
                    w.draw(cx).clear(cx);
                })
                .unwrap();
            cx.background_executor()
                .timer(std::time::Duration::from_millis(100))
                .await;
            window
                .update(cx, |v, w, cx| {
                    assert!(v.prompting(w, cx));
                    // Ctrl+Left and Right move by words there, not between files.
                    assert!(v.writing(w, cx));
                    let input = v.terminals.talks.prompts[&tab].clone();
                    input.update(cx, |input, cx| input.type_text("next", cx));
                    // The turn goes on: it waits in the queue of the service.
                    v.send_prompt(cx);
                    assert_eq!(input.read(cx).text(), "");
                })
                .unwrap();
            assert_eq!(prompts(), ["next"]);
            answers.answer([Update::Conversation(
                tab,
                conversation(Phase::Ready, Vec::new()),
            )]);
            window
                .update(cx, |v, _, cx| {
                    v.poll_terminals(cx);
                    let input = v.terminals.talks.prompts[&tab].clone();
                    input.update(cx, |input, cx| input.type_text("then", cx));
                    v.send_prompt(cx);
                    assert_eq!(input.read(cx).text(), "");
                })
                .unwrap();
            assert_eq!(prompts(), ["then"]);
            // Something asked takes the keys back from the rest of the window.
            window
                .update(cx, |v, w, cx| {
                    let elsewhere = v.focus.clone();
                    w.focus(&elsewhere, cx);
                    assert!(!v.prompting(w, cx));
                })
                .unwrap();
            let again = Ask { id: 2, ..again };
            answers.answer([Update::Conversation(
                tab,
                conversation(Phase::Working, vec![again]),
            )]);
            window.update(cx, |v, _, cx| v.poll_terminals(cx)).unwrap();
            gpui::AnyWindowHandle::from(window)
                .update(cx, |_, w, cx| {
                    w.refresh();
                    w.draw(cx).clear(cx);
                })
                .unwrap();
            cx.background_executor()
                .timer(std::time::Duration::from_millis(100))
                .await;
            window
                .update(cx, |v, w, cx| assert!(v.prompting(w, cx)))
                .unwrap();
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#[test]
fn chat_controls_tune_each_agent_during_a_turn_without_restarting() {
    use pr00fview_core::domain::session::{Model, Slash};
    let answers = FakeHost::default();
    let conversation = Arc::new(Conversation {
        phase: Phase::Working,
        commands: vec![Slash {
            name: "review".into(),
            about: "Reviews".into(),
        }],
        models: vec![Model {
            id: "provider/real-id".into(),
            name: "Display name".into(),
            efforts: vec!["low".into(), "high".into()],
        }],
        ..Conversation::default()
    });
    gpui_platform::headless().run(move |cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let open = cx.open_window(Default::default(), move |_, cx| {
            cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx))
        });
        cx.spawn(async move |cx| {
            let window = open.await.expect("window");
            window
                .update(cx, |v, w, cx| {
                    v.adopt_terminals(SavedList::default(), Box::new(answers.clone()), cx);
                    let id = v.add_terminal(cx);
                    v.open_terminal(id, w, cx);
                    for agent in [Agent::Codex, Agent::Pi, Agent::OpenCode, Agent::Antigravity] {
                        v.open_tab_with(Some(Starter::Integrated(agent)), w, cx);
                        let tab = v.terminals.current_tab().unwrap().id;
                        answers.answer([
                            Update::Link(Link::Connected),
                            Update::State(tab, TabState::Live),
                            Update::Conversation(tab, conversation.clone()),
                        ]);
                        v.poll_terminals(cx);
                        let input = v.terminals.talks.prompts[&tab].clone();
                        let write = |text: &str, cx: &mut Context<ReviewView>| {
                            input.update(cx, |input, cx| {
                                input.reset("", cx);
                                input.type_text(text, cx);
                            });
                        };
                        for exclusive in ["/permissions", "/resume"] {
                            write(exclusive, cx);
                            assert!(!v.menu_key("tab", cx));
                        }
                        write("/rev", cx);
                        assert!(v.menu_key("tab", cx));
                        assert_eq!(input.read(cx).text(), "/review ");
                        answers.asked();
                        write("/model", cx);
                        v.send_prompt(cx);
                        assert!(v.menu_key("enter", cx));
                        write("/effort", cx);
                        v.send_prompt(cx);
                        assert!(v.menu_key("right", cx));
                        assert!(v.menu_key("enter", cx));
                        assert!(matches!(answers.asked().as_slice(), [
                            Command::Agent(AgentCommand::Tune { model: Some(id), effort: None, .. }),
                            Command::Agent(AgentCommand::Tune { model: None, effort: Some(level), .. }),
                        ] if id == "provider/real-id" && level == "high"));
                        let ready = Conversation {
                            phase: Phase::Ready,
                            ..Conversation::default()
                        };
                        answers.answer([Update::Conversation(tab, Arc::new(ready))]);
                        v.poll_terminals(cx);
                        for command in ["/new", "/clear"] {
                            write(command, cx);
                            v.send_prompt(cx);
                            assert!(matches!(answers.asked().as_slice(), [
                                Command::Agent(AgentCommand::Restart { resume: None, .. })
                            ]));
                        }
                    }
                })
                .unwrap();
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#[test]
fn the_commands_of_claude_start_over_continue_and_change_the_model() {
    use pr00fview_core::domain::session::{Model, Options, Slash};
    let host = FakeHost::default();
    let asked = host.clone();
    let restarts = move || {
        let found = asked.asked().into_iter().filter_map(|c| match c {
            Command::Agent(AgentCommand::Restart {
                options, resume, ..
            }) => Some((options, resume)),
            Command::Agent(AgentCommand::Prompt { text, .. }) => {
                Some((Options::default(), Some(format!("sent {text}"))))
            }
            Command::Agent(AgentCommand::Tune { model, .. }) => Some((
                Options {
                    model,
                    ..Options::default()
                },
                Some("tuned".into()),
            )),
            _ => None,
        });
        found.collect::<Vec<_>>()
    };
    let conversation = Arc::new(Conversation {
        phase: Phase::Ready,
        session: Some("now".into()),
        commands: vec![Slash {
            name: "review".into(),
            about: "Reviews".into(),
        }],
        models: vec![Model {
            id: "sonnet".into(),
            name: "Sonnet".into(),
            efforts: vec!["low".into()],
        }],
        ..Conversation::default()
    });
    let answers = host.clone();
    gpui_platform::headless().run(move |cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let open = cx.open_window(Default::default(), move |_, cx| {
            cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx))
        });
        cx.spawn(async move |cx| {
            let window = open.await.expect("window");
            window
                .update(cx, |v, w, cx| {
                    v.adopt_terminals(SavedList::default(), Box::new(answers.clone()), cx);
                    let id = v.add_terminal(cx);
                    v.open_terminal(id, w, cx);
                    v.open_tab_with(Some(Starter::Integrated(Agent::ClaudeCode)), w, cx);
                    let tab = v.terminals.current_tab().unwrap().id;
                    answers.answer([
                        Update::Link(Link::Connected),
                        Update::State(tab, TabState::Live),
                        Update::Conversation(tab, conversation),
                    ]);
                    v.poll_terminals(cx);
                    let input = v.terminals.talks.prompts[&tab].clone();
                    let write = |text: &str, cx: &mut Context<ReviewView>| {
                        input.update(cx, |input, cx| {
                            input.reset("", cx);
                            input.type_text(text, cx);
                        });
                    };
                    write("/new", cx);
                    v.send_prompt(cx);
                    assert_eq!(input.read(cx).text(), "");
                    // The model is chosen from its list, on the same conversation.
                    write("/model", cx);
                    v.send_prompt(cx);
                    assert!(v.menu_key("enter", cx));
                    // Writing something else closes a list, so Enter sends what was written.
                    write("/model", cx);
                    v.send_prompt(cx);
                    write("hello", cx);
                    assert!(!v.menu_key("enter", cx));
                    // The agent's own command is written first, then sent as it is.
                    write("/rev", cx);
                    assert!(v.menu_key("tab", cx));
                    assert_eq!(input.read(cx).text(), "/review ");
                    v.send_prompt(cx);
                    // Attached files go with the next prompt, not with a command.
                    v.attach(tab, vec!["/tmp/a.png".into()], cx);
                    write("/review ", cx);
                    v.send_prompt(cx);
                    write("", cx);
                    v.send_prompt(cx);
                    v.send_prompt(cx);
                })
                .unwrap();
            let sonnet = Options {
                model: Some("sonnet".into()),
                ..Options::default()
            };
            assert_eq!(
                restarts(),
                [
                    (Options::default(), None),
                    // The model changes where the conversation runs.
                    (sonnet, Some("tuned".into())),
                    (Options::default(), Some("sent /review".into())),
                    (Options::default(), Some("sent /review".into())),
                    (
                        Options::default(),
                        Some("sent Attached files:\n- /tmp/a.png".into())
                    ),
                ]
            );
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#[test]
fn the_effort_list_starts_on_the_level_in_use() {
    use pr00fview_core::domain::session::{Model, Slash};
    gpui_platform::headless().run(move |cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let open = cx.open_window(Default::default(), move |_, cx| {
            cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx))
        });
        cx.spawn(async move |cx| {
            let window = open.await.expect("window");
            window
                .update(cx, |v, w, cx| {
                    let (host, _) = connected(v, cx);
                    v.open_tab_with(Some(Starter::Integrated(Agent::ClaudeCode)), w, cx);
                    let tab = v.terminals.current_tab().unwrap().id;
                    let conversation = Conversation {
                        phase: Phase::Ready,
                        commands: Vec::<Slash>::new(),
                        models: vec![Model {
                            id: "default".into(),
                            name: "Default".into(),
                            efforts: vec!["low".into(), "medium".into(), "high".into()],
                        }],
                        // Nothing chosen: the agent says what it applies.
                        effort: Some("medium".into()),
                        ..Conversation::default()
                    };
                    host.answer([
                        Update::State(tab, TabState::Live),
                        Update::Conversation(tab, Arc::new(conversation)),
                    ]);
                    v.poll_terminals(cx);
                    let input = v.terminals.talks.prompts[&tab].clone();
                    input.update(cx, |input, cx| input.type_text("/effort", cx));
                    v.send_prompt(cx);
                    assert!(v.menu_key("right", cx));
                    assert!(v.menu_key("enter", cx));
                    let tuned: Vec<_> = host
                        .asked()
                        .into_iter()
                        .filter_map(|c| match c {
                            Command::Agent(AgentCommand::Tune { effort, .. }) => effort,
                            _ => None,
                        })
                        .collect();
                    assert_eq!(tuned, ["high"]);
                })
                .unwrap();
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#[test]
fn the_sessions_of_the_open_project_are_listed_first() {
    use pr00fview_core::domain::task_list::TaskList;
    with_view(|v, cx| {
        connected(v, cx);
        let project = PathBuf::from("/w/web");
        v.assume_tasks(
            &[
                at("/w/api", "/w/api", "main"),
                at("/w/web", "/w/web", "main"),
            ],
            &project,
            TaskList::default(),
        );
        let listed = |v: &ReviewView, cx: &Context<ReviewView>| {
            let groups = v.overview_groups(cx);
            groups.into_iter().map(|g| g.folder).collect::<Vec<_>>()
        };
        for open in ["/w/web", "/w/api"] {
            v.root = Some(open.into());
            assert_eq!(listed(v, cx).first(), Some(&PathBuf::from(open)));
            assert_eq!(listed(v, cx).len(), 2);
        }
    });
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

#[test]
fn reusable_commands_require_explicit_opt_in_and_a_simple_base() {
    with_view(|v, cx| {
        let (host, _) = connected(v, cx);
        v.terminals.command_form = Some(Kind::Test);
        v.terminals.allow_args = true;
        v.terminals
            .command_name
            .update(cx, |input, cx| input.reset("test", cx));
        v.terminals
            .command_line
            .update(cx, |input, cx| input.reset("make test | cat", cx));
        assert!(!v.add_written_command(cx));
        v.terminals
            .command_line
            .update(cx, |input, cx| input.reset("make test", cx));
        assert!(v.add_written_command(cx));
        assert_eq!(
            host.asked(),
            [Command::Commands(CommandAction::AddWithArgs {
                folder: "terminals".into(),
                label: "test".into(),
                command: "make test".into(),
                kind: Kind::Test,
            })]
        );
    });
}

#[test]
fn reusable_approval_and_plain_run_never_include_previous_arguments() {
    with_view(|v, cx| {
        let (host, _) = connected(v, cx);
        let mut entry = idle_command(1, "test", None);
        entry.declaration.allow_args = true;
        entry.declaration.approved = false;
        entry.declaration.args = vec!["old".into()];
        v.approve_command(&entry.declaration, cx);
        assert_eq!(
            host.asked(),
            [Command::Commands(CommandAction::ApproveWithArgs {
                folder: "terminals".into(),
                label: "test".into(),
                command: "make test".into(),
                overrides: false,
                kind: Kind::Test,
            })]
        );
        entry.declaration.approved = true;
        hear(v, &host, std::slice::from_ref(&entry), cx);
        v.terminals.args_for = Some(entry.declaration.clone());
        v.terminals
            .command_args
            .update(cx, |input, cx| input.reset("--filter 'two words'", cx));
        assert!(v.submit_args(cx));
        assert!(v.terminals.args_for.is_none());
        v.run_declared("terminals".into(), "test".into(), cx);
        assert_eq!(
            host.asked(),
            [
                Command::Commands(CommandAction::RunWithArgs {
                    folder: "terminals".into(),
                    label: "test".into(),
                    command: "make test".into(),
                    args: vec!["--filter".into(), "two words".into()],
                }),
                Command::Commands(CommandAction::Run {
                    folder: "terminals".into(),
                    label: "test".into()
                }),
            ]
        );
        v.terminals.args_for = Some(entry.declaration.clone());
        entry.declaration.command = "other".into();
        hear(v, &host, &[entry], cx);
        assert!(v.terminals.args_for.is_none());
        assert!(!v.submit_args(cx));
        assert!(host.asked().is_empty());
    });
}

#[test]
fn a_run_command_is_marked_without_turning() {
    use crate::ui::commands::Mark;
    with_view(|v, cx| {
        let (host, _) = connected(v, cx);
        let running = Some(Progress {
            running: true,
            elapsed: Default::default(),
            overdue: false,
            cpu: None,
        });
        let mut server = idle_command(1, "run", None);
        server.run = running;
        hear(v, &host, std::slice::from_ref(&server), cx);
        assert_eq!(v.footer_mark(Kind::Run), Some(Mark::Serving));
        assert_eq!(v.commands_mark(), Some(Mark::Serving));
        // Work that ends still turns, also beside a server.
        let mut test = idle_command(2, "test", None);
        test.run = running;
        hear(v, &host, &[server, test], cx);
        assert_eq!(v.commands_mark(), Some(Mark::Running));
    });
}

#[test]
fn a_command_first_seen_already_failed_is_marked() {
    use crate::ui::commands::Mark;
    with_view(|v, cx| {
        let (host, _) = connected(v, cx);
        let failed = Some(Outcome::Failed(None, Default::default()));
        // What had already failed when the window connected is not news.
        let old = idle_command(1, "check", failed);
        hear(v, &host, std::slice::from_ref(&old), cx);
        assert_eq!(v.footer_mark(Kind::Check), None);
        // One that never started is heard of only once it ended.
        let build = idle_command(2, "build", None);
        hear(v, &host, &[old.clone(), build], cx);
        let build = idle_command(2, "build", failed);
        let test = idle_command(3, "test", failed);
        hear(v, &host, &[old, build, test], cx);
        assert_eq!(v.footer_mark(Kind::Build), Some(Mark::Failed));
        assert_eq!(v.footer_mark(Kind::Test), Some(Mark::Failed));
        assert_eq!(v.footer_mark(Kind::Check), None);
    });
}

static PROMPTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[test]
fn only_ai_starts_a_session_on_what_was_written_and_reads_files_over_it() {
    let done = std::rc::Rc::new(std::cell::Cell::new(false));
    let ran = done.clone();
    gpui_platform::headless().run(move |cx| {
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        services.save_prompt = |text| {
            PROMPTS.lock().unwrap().push(text.into());
            Ok("/state/1.md".into())
        };
        services.read_disk = Arc::new(|_| Ok("one\ntwo\n".into()));
        let view = cx.new(|cx| test_view(services, &std::env::temp_dir(), vec![], cx));
        let shown = view.clone();
        let open = cx.open_window(Default::default(), move |_, _| shown);
        cx.spawn(async move |cx| {
            let window = open.await.expect("window");
            let host = FakeHost::default();
            let press = |key: &'static str| gpui::KeystrokeEvent {
                keystroke: gpui::Keystroke::parse(key).unwrap(),
                input_preference: gpui::InputPreference::KeyBindings,
                action: None,
                context_stack: Vec::new(),
            };
            let written = "fix it; $(rm -rf ~) 'now'";
            window
                .update(cx, |v, window, cx| {
                    crate::ui::welcome::set_stored(Some("agents"));
                    assert!(v.only_ai());
                    v.connect_terminals(SavedList::default(), Box::new(host.clone()), cx);
                    v.arrange(window, cx);
                    assert!(!v.terminals.shown && v.terminals.sessions.all().is_empty());
                    host.asked();

                    // Without the service the text stays and nothing is sent.
                    v.terminals.link = Link::Reconnecting;
                    v.chat
                        .composer
                        .update(cx, |input, cx| input.type_text(written, cx));
                    v.intercept(&press("enter"), window, cx);
                    assert!(PROMPTS.lock().unwrap().is_empty());
                    assert_eq!(v.chat.composer.read(cx).text(), written);

                    v.terminals.link = Link::Connected;
                    v.intercept(&press("ctrl-p"), window, cx);
                    assert!(v.nav.quick.is_none(), "the file picker opened");
                    v.intercept(&press("enter"), window, cx);
                })
                .unwrap();
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            window
                .update(cx, |v, window, cx| {
                    assert_eq!(*PROMPTS.lock().unwrap(), [written]);
                    assert!(v.terminals.shown);
                    assert_eq!(v.terminals.sessions.all().len(), 1);
                    assert!(v.chat.composer.read(cx).text().is_empty());
                    let typed: Vec<_> = host
                        .asked()
                        .into_iter()
                        .filter_map(|c| match c {
                            Command::Paste(line) => Some(line),
                            _ => None,
                        })
                        .collect();
                    let file = "/state/1.md";
                    let line = pr00fview_core::domain::agent::first_prompt_line(
                        pr00fview_core::domain::agent::Agent::ClaudeCode,
                        file,
                        cfg!(windows),
                    );
                    assert_eq!(typed, [line.unwrap()]);

                    // A path is read over the session, which stays; Escape returns to it.
                    v.open_linked("/elsewhere/a.rs".into(), Some(2), cx);
                    assert!(v.terminals.shown && v.editor.is_none());
                    assert_eq!(v.chat_reading(), Some(Path::new("/elsewhere/a.rs")));
                    v.intercept(&press("escape"), window, cx);
                    assert!(v.chat_reading().is_none() && v.terminals.shown);
                    // So does choosing a session, and one chosen is over Settings.
                    let id = v.terminals.selected.unwrap();
                    v.show_file("/elsewhere/b.rs".into(), cx);
                    v.open_terminal(id, window, cx);
                    assert!(v.chat_reading().is_none());
                    v.show_settings(cx);
                    assert!(v.chat_in_settings());
                    v.open_terminal(id, window, cx);
                    assert!(!v.chat_in_settings() && v.terminals.shown);

                    // The integrated default receives the request through the service, never in a shell.
                    v.chat_home(window, cx);
                    crate::ui::ai::set_default_agent("agy-acp");
                    v.chat
                        .composer
                        .update(cx, |input, cx| input.type_text("hello", cx));
                    host.asked();
                    v.chat_send(window, cx);
                    let tab = v.terminals.current_tab().unwrap().id;
                    let asked = host.asked();
                    assert!(
                        asked.iter().any(|c| matches!(c,
                            Command::Agent(AgentCommand::StartProfile {
                                tab: t, agent: Agent::Antigravity, first: Some(text), ..
                            }) if *t == tab && text == "hello"
                        )),
                        "{asked:?}"
                    );
                    assert!(
                        !asked
                            .iter()
                            .any(|c| matches!(c, Command::Launch { .. } | Command::Paste(_)))
                    );
                    assert_eq!(*PROMPTS.lock().unwrap(), [written]);
                    assert_eq!(v.chat.composer.read(cx).text(), "hello");
                    host.answer([Update::Conversation(
                        tab,
                        Arc::new(Conversation {
                            entries: vec![Entry::Prompt("hello".into())],
                            ..Conversation::default()
                        }),
                    )]);
                    v.poll_terminals(cx);
                    assert!(v.chat.composer.read(cx).text().is_empty());
                    crate::ui::ai::set_default_agent("");
                    crate::ui::welcome::set_stored(None);
                })
                .unwrap();
            ran.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert!(done.get());
}

#[test]
fn only_ai_keeps_in_the_box_what_no_session_was_started_on() {
    let done = std::rc::Rc::new(std::cell::Cell::new(false));
    let ran = done.clone();
    gpui_platform::headless().run(move |cx| {
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        services.save_prompt = |_| Ok("/state/2.md".into());
        let root = std::env::temp_dir();
        let view = cx.new(|cx| test_view(services, &root, vec![], cx));
        let shown = view.clone();
        let open = cx.open_window(Default::default(), move |_, _| shown);
        cx.spawn(async move |cx| {
            let window = open.await.expect("window");
            let executor = cx.background_executor().clone();
            let pause = || executor.timer(Duration::from_millis(100));
            let type_in = |v: &mut ReviewView, text: &str, cx: &mut Context<ReviewView>| {
                v.chat
                    .composer
                    .update(cx, |input, cx| input.type_text(text, cx));
            };

            // The project folder is gone.
            window
                .update(cx, |v, window, cx| {
                    v.connect_terminals(SavedList::default(), Box::new(FakeHost::default()), cx);
                    v.terminals.link = Link::Connected;
                    v.chat.project = Some("/pr00fview-no-such-folder".into());
                    type_in(v, "first", cx);
                    v.chat_send(window, cx);
                })
                .unwrap();
            pause().await;
            // The service is lost while the prompt is saved.
            window
                .update(cx, |v, window, cx| {
                    assert!(v.terminals.sessions.all().is_empty());
                    assert_eq!(v.chat.composer.read(cx).text(), "first");
                    assert!(v.notice.take().is_some());
                    v.chat.project = None;
                    v.chat_send(window, cx);
                    v.terminals.link = Link::Reconnecting;
                })
                .unwrap();
            pause().await;
            // Text typed while the prompt is saved.
            window
                .update(cx, |v, window, cx| {
                    assert!(v.terminals.sessions.all().is_empty());
                    assert_eq!(v.chat.composer.read(cx).text(), "first");
                    assert!(v.notice.take().is_some());
                    v.terminals.link = Link::Connected;
                    v.chat_send(window, cx);
                    type_in(v, " and more", cx);
                })
                .unwrap();
            pause().await;
            window
                .update(cx, |v, _, cx| {
                    assert_eq!(v.terminals.sessions.all().len(), 1);
                    assert_eq!(v.chat.composer.read(cx).text(), "first and more");
                })
                .unwrap();
            ran.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert!(done.get());
}

#[test]
fn a_bar_with_workers_tells_the_orchestrator_from_them() {
    use crate::ui::terminals::Role;
    with_view(|v, cx| {
        let (_, [(main, first), (worker, _)]) = connected(v, cx);
        v.show_terminal(main, cx);
        // Alone, there is nobody to tell apart.
        assert_eq!(v.bar_role(main), None);
        assert_eq!(v.window_title(), "Pr00fview");

        v.terminals.sessions.set_spawner(worker, first);
        v.terminals.sessions.rename(worker, "feat/x");
        assert_eq!(v.bar_role(main), Some(Role::Orchestrator));
        assert_eq!(v.bar_role(worker), Some(Role::Worker));
        // The title still spells out the role selected on the bar.
        assert_ne!(Role::Orchestrator.name(), Role::Worker.name());
        assert_ne!(Role::Orchestrator.color(), Role::Worker.color());

        let title = v.window_title();
        let orchestrator = format!("Pr00fview — {}: ", Role::Orchestrator.name());
        assert!(title.starts_with(&orchestrator), "{title}");
        v.show_terminal(worker, cx);
        assert_eq!(v.window_title(), "Pr00fview — Worker: feat/x");
    });
}

#[test]
fn the_common_commands_are_in_the_bar_of_files_with_no_file_open() {
    with_view(|v, cx| {
        let (host, _) = connected(v, cx);
        assert!(v.file_bar(None, cx).is_none());
        let entry = |label: &str, id| CommandEntry {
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
                last: None,
            },
            run: None,
            log: None,
            tabs: None,
        };
        // A custom command stays in the footer's list.
        host.answer([Update::Commands(vec![entry("deploy", 1)], Limit::default())]);
        v.poll_terminals(cx);
        assert_eq!(v.action_buttons(cx).len(), 0);
        assert!(v.file_bar(None, cx).is_none());

        let both = vec![entry("deploy", 1), entry("test", 2)];
        host.answer([Update::Commands(both, Limit::default())]);
        v.poll_terminals(cx);
        assert_eq!(v.action_buttons(cx).len(), 1);
        assert!(v.file_bar(None, cx).is_some());
    });
}

#[test]
fn pressing_a_task_under_way_shows_the_terminal_of_its_worker() {
    use pr00fview_core::domain::task_list::TaskList;
    with_view(|v, cx| {
        let (host, ids) = connected(v, cx);
        let tab = agent_tab(v, &host, ids[1].0, Activity::Working, cx);
        let project = PathBuf::from("/w/api");
        let mut list = TaskList::default();
        list.add("builds", Some("1"), Some("feat/x"));
        list.add("waits", Some("1"), None);
        v.assume_tasks(&[at("/w/api", "/w/web", "feat/x")], &project, list);
        v.show_terminal(ids[0].0, cx);

        // A task nobody works on has no terminal to show.
        assert!(!v.show_task_worker(&project, 2, cx));
        assert_eq!(v.terminals.selected, Some(ids[0].0));

        assert!(v.show_task_worker(&project, 1, cx));
        assert_eq!(v.terminals.selected, Some(ids[1].0));
        let session = v.terminals.sessions.get(ids[1].0).unwrap();
        assert_eq!(session.active_tab().id, tab);
    });
}

#[test]
fn a_view_off_screen_is_dotted_when_it_changes_until_it_is_opened() {
    use crate::ui::settings::BesideView;
    use pr00fview_core::domain::task_list::TaskList;
    with_view(|v, cx| {
        let (host, ids) = connected(v, cx);
        let project = PathBuf::from("/w/api");
        let places = [
            at("/w/api", "/w/web", "feat/x"),
            at("/w/api", "/w/api", "main"),
        ];
        let mut list = TaskList::default();
        list.add("waits", Some("1"), None);
        v.assume_tasks(&places, &project, list.clone());
        v.show_terminal(ids[0].0, cx);
        v.terminals.diff.open = true;
        let mut entry = CommandEntry {
            declaration: Declaration {
                allow_args: false,
                args: Vec::new(),
                id: 1,
                folder: "terminals".into(),
                label: "test".into(),
                command: "make test".into(),
                overrides: false,
                kind: Kind::Test,
                approved: true,
                longest: None,
                last: None,
            },
            run: None,
            log: None,
            tabs: None,
        };
        let told = |v: &mut ReviewView, entry: &CommandEntry, cx: &mut Context<ReviewView>| {
            host.answer([Update::Commands(vec![entry.clone()], Limit::default())]);
            v.poll_terminals(cx);
            v.note_beside();
        };
        let dots =
            |v: &ReviewView| [BesideView::Diff, BesideView::Tasks].map(|view| v.dotted(view));
        // What is there first is not news.
        told(v, &entry, cx);
        assert_eq!(dots(v), [false; 2]);

        list.add("new", Some("1"), None);
        v.assume_tasks(&places, &project, list.clone());
        entry.declaration.last = Some(Outcome::Passed(Default::default()));
        told(v, &entry, cx);
        assert_eq!(dots(v), [false, true]);

        v.choose_beside_view(BesideView::Tasks, cx);
        v.note_beside();
        assert_eq!(dots(v), [false, false]);
        // What changes on screen is seen.
        list.add("more", Some("1"), None);
        v.assume_tasks(&places, &project, list);
        v.note_beside();
        v.choose_beside_view(BesideView::Diff, cx);
        v.note_beside();
        assert_eq!(dots(v), [false, false]);
    });
}

#[test]
fn the_plus_uses_the_default_mode_for_sessions_and_tabs() {
    let done = std::rc::Rc::new(std::cell::Cell::new(false));
    let ran = done.clone();
    gpui_platform::headless().run(move |cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let view = cx.new(|cx| {
            let mut view = test_view(services, Path::new("plus-menu"), vec![], cx);
            Arc::get_mut(&mut view.services).unwrap().installed =
                |program| ["codex", "claude", "opencode"].contains(&program);
            view
        });
        let shown = view.clone();
        let open = cx.open_window(Default::default(), move |_, _| shown);
        cx.spawn(async move |cx| {
            let window = open.await.expect("window");
            let host = FakeHost::default();
            let press = |place, cx: &mut gpui::AsyncApp| {
                window
                    .update(cx, |v, w, cx| {
                        v.press_plus(place, Default::default(), w, cx)
                    })
                    .unwrap();
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(100))
            };
            window
                .update(cx, |v, _, cx| {
                    crate::ui::ai::set_default_agent("codex-acp");
                    v.adopt_terminals(SavedList::default(), Box::new(host.clone()), cx);
                })
                .unwrap();
            press(Plus::Session, cx).await;
            window
                .update(cx, |v, window, cx| {
                    // The mode applies to all choices with just the CLIs installed.
                    let claude = Starter::Integrated(Agent::ClaudeCode);
                    assert_eq!(
                        v.new_menu_entries(),
                        Some(vec![
                            Starter::Integrated(Agent::Codex),
                            claude,
                            Starter::Integrated(Agent::OpenCode)
                        ])
                    );
                    assert!(v.terminals.sessions.all().is_empty());
                    host.asked();
                    v.choose_new(Some(claude), window, cx);
                    assert_eq!(v.new_menu_entries(), None);
                    assert_eq!(v.terminals.sessions.len(), 1);
                    let asked = host.asked();
                    assert!(asked.iter().any(|c| matches!(
                        c,
                        Command::Agent(AgentCommand::StartProfile {
                            agent: Agent::ClaudeCode,
                            ..
                        })
                    )));
                    assert!(
                        !asked
                            .iter()
                            .any(|c| matches!(c, Command::Paste(_) | Command::Launch { .. }))
                    );
                })
                .unwrap();
            press(Plus::Tab, cx).await;
            window
                .update(cx, |v, window, cx| {
                    let codex = Starter::Integrated(Agent::Codex);
                    assert!(v.new_menu_entries().unwrap().contains(&codex));
                    v.choose_new(Some(codex), window, cx);
                    assert!(host.asked().iter().any(|c| matches!(
                        c,
                        Command::Agent(AgentCommand::StartProfile {
                            agent: Agent::Codex,
                            ..
                        })
                    )));
                    crate::ui::ai::set_default_agent("claude");
                })
                .unwrap();
            // Switching back to terminal mode still allows a plain tab.
            press(Plus::Tab, cx).await;
            window
                .update(cx, |v, window, cx| {
                    assert_eq!(
                        v.new_menu_entries(),
                        Some(vec![
                            Starter::Terminal(Agent::Codex),
                            Starter::Terminal(Agent::ClaudeCode),
                            Starter::Terminal(Agent::OpenCode),
                        ])
                    );
                    v.choose_new(None, window, cx);
                    assert_eq!(v.terminals.sessions.len(), 1);
                    assert_eq!(v.terminals.sessions.all()[0].tabs.len(), 3);
                    assert!(!host.asked().iter().any(|c| matches!(c, Command::Paste(_))));
                    // With AI off no agent is offered: the terminal opens at once.
                    crate::ui::ai::set_stored("agents=off");
                    v.press_plus(Plus::Session, Default::default(), window, cx);
                    assert_eq!(v.new_menu_entries(), None);
                    assert_eq!(v.terminals.sessions.len(), 2);
                    crate::ui::ai::set_stored("");
                    crate::ui::ai::set_default_agent("");
                })
                .unwrap();
            ran.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert!(done.get());
}

#[test]
fn the_icon_of_a_tab_names_its_agent_and_takes_the_color_of_its_state() {
    use crate::ui::style::Icon;
    use crate::ui::theme::ink;
    with_view(|v, cx| {
        let (host, [(main, _), _]) = connected(v, cx);
        let tab = agent_tab(v, &host, main, Activity::Working, cx);
        let mark = v.tab_mark(tab);
        assert_ne!(mark.icon, Icon::Terminal);
        let agent = v.terminals.agent(tab).unwrap().agent.name();
        for (activity, color, asks) in [
            (Activity::Working, ink::amber(), false),
            (Activity::AwaitingReply, ink::amber(), true),
            (Activity::Done, ink::green(), false),
            (Activity::Error, ink::red(), false),
        ] {
            say(v, &host, tab, activity, cx);
            let mark = v.tab_mark(tab);
            let state = crate::ui::terminals::activity_text(Some(activity));
            assert_eq!((mark.color, mark.asks), (color, asks), "{state}");
            assert_eq!(mark.hint, format!("{agent}: {state}"));
        }
    });
}

#[test]
fn each_agent_has_its_own_icon_and_a_shell_the_terminal_one() {
    use crate::ui::style::Icon;
    use crate::ui::theme::ink;
    with_view(|v, cx| {
        let (host, [(_, first), _]) = connected(v, cx);
        let shell = v.tab_mark(first);
        assert_eq!(shell.icon, Icon::Terminal);
        assert_eq!(
            (shell.color, shell.hint.as_str()),
            (ink::muted(), "Terminal")
        );
        let mut seen = vec![Icon::Terminal];
        for agent in Agent::ALL {
            let presence = Presence {
                agent,
                activity: None,
            };
            host.answer([Update::Agent(first, Some(presence))]);
            v.poll_terminals(cx);
            let mark = v.tab_mark(first);
            assert!(!seen.contains(&mark.icon), "{}", agent.name());
            seen.push(mark.icon);
            // With no state to tell, its own color and not the shell's grey.
            let own = match agent {
                Agent::ClaudeCode => 0xd97757,
                Agent::Antigravity => 0x3186ff,
                _ => ink::white(),
            };
            assert_eq!(mark.color, own, "{}", agent.name());
            let none = crate::ui::terminals::activity_text(None);
            assert_eq!(mark.hint, format!("{}: {none}", agent.name()));
        }
    });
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

#[test]
fn blocking_holds_whatever_another_window_chose_and_drops_what_waits() {
    gpui_platform::headless().run(move |cx| {
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        services.ai_choices = choices_on_disk;
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        let host = view.update(cx, blocking_script);
        let unblock = cx.background_executor().timer(Duration::from_millis(100));
        let switch_off = cx.background_executor().timer(Duration::from_millis(200));
        let said = cx.background_executor().timer(Duration::from_millis(300));
        cx.spawn(async move |cx| {
            unblock.await;
            cx.update(|cx| view.update(cx, |v, cx| blocked_then_allowed(v, &host, cx)));
            switch_off.await;
            cx.update(|cx| view.update(cx, |v, cx| switched_off_yolo(v, &host, cx)));
            said.await;
            cx.update(|_| switched_off_in_settings(&host));
        })
        .detach();
        stop_after(cx, 400, |_| {});
    });
}

fn blocking_script(v: &mut ReviewView, cx: &mut Context<ReviewView>) -> FakeHost {
    use crate::ui::commands::Level;
    let (host, _) = connected(v, cx);
    let entry = |id, running| CommandEntry {
        declaration: Declaration {
            allow_args: false,
            args: Vec::new(),
            id,
            folder: "terminals".into(),
            label: format!("job{id}"),
            command: "make".into(),
            overrides: false,
            kind: Kind::Custom,
            approved: true,
            longest: None,
            last: None,
        },
        run: Some(Progress {
            running,
            elapsed: Default::default(),
            overdue: false,
            cpu: None,
        }),
        log: None,
        tabs: None,
    };
    v.terminals.commands = vec![entry(1, true), entry(2, false)];
    // This window last read them off; another one has allowed them since.
    crate::ui::ai::set_stored("commands=off");
    v.choose_level(Level::Blocked, cx);
    host
}

fn blocked_then_allowed(v: &mut ReviewView, host: &FakeHost, cx: &mut Context<ReviewView>) {
    use crate::ui::commands::Level;
    use pr00fview_core::domain::agent::AiFeature;
    let stored = choices_on_disk(&[]).unwrap();
    assert!(!AiFeature::Commands.enabled(&stored), "{stored}");
    let stop = |id| Command::Commands(CommandAction::Stop(id));
    assert_eq!(host.asked(), [stop(2)]);

    // Switching them off in Settings ends yolo, which would resume by itself.
    v.choose_level(Level::Ask, cx);
}

fn switched_off_yolo(v: &mut ReviewView, host: &FakeHost, cx: &mut Context<ReviewView>) {
    use pr00fview_core::domain::agent::AiFeature;
    v.terminals.commands.clear();
    v.terminals.yolo = true;
    host.asked();
    v.toggle_feature(AiFeature::Commands, cx);
}

fn switched_off_in_settings(host: &FakeHost) {
    assert_eq!(
        host.asked(),
        [Command::Commands(CommandAction::Yolo(false))]
    );
}

#[test]
fn a_message_that_grows_stays_in_view_once_its_markdown_is_read() {
    use pr00fview_core::domain::markdown::{Block, Prose};
    let host = FakeHost::default();
    let conversation = |paragraphs: usize| {
        Arc::new(Conversation {
            entries: vec![Entry::Message {
                id: "m".into(),
                text: "A line of the answer.\n\n".repeat(paragraphs),
            }],
            phase: Phase::Working,
            ..Conversation::default()
        })
    };
    let answers = host.clone();
    gpui_platform::headless().run(move |cx| {
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        // A paragraph a line, so what is read is as tall as the text.
        services.markdown = |text| {
            let lines = text.lines().filter(|line| !line.is_empty());
            lines
                .map(|line| {
                    Block::Paragraph(Prose {
                        text: line.into(),
                        ..Prose::default()
                    })
                })
                .collect()
        };
        let open = cx.open_window(Default::default(), move |_, cx| {
            cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx))
        });
        cx.spawn(async move |cx| {
            let window = open.await.expect("window");
            let tab = window
                .update(cx, |v, w, cx| {
                    v.adopt_terminals(SavedList::default(), Box::new(answers.clone()), cx);
                    let id = v.add_terminal(cx);
                    v.open_terminal(id, w, cx);
                    v.open_tab_with(Some(Starter::Integrated(Agent::OpenCode)), w, cx);
                    v.terminals.current_tab().unwrap().id
                })
                .unwrap();
            answers.answer([
                Update::Link(Link::Connected),
                Update::State(tab, TabState::Live),
            ]);
            // The window shows the tab before its conversation arrives.
            window.update(cx, |v, _, cx| v.poll_terminals(cx)).unwrap();
            gpui::AnyWindowHandle::from(window)
                .update(cx, |_, w, cx| {
                    w.refresh();
                    w.draw(cx).clear(cx);
                })
                .unwrap();
            for paragraphs in [60, 120] {
                answers.answer([Update::Conversation(tab, conversation(paragraphs))]);
                window.update(cx, |v, _, cx| v.poll_terminals(cx)).unwrap();
                // Drawn before the Markdown is read, and again after.
                for _ in 0..2 {
                    gpui::AnyWindowHandle::from(window)
                        .update(cx, |_, w, cx| {
                            w.refresh();
                            w.draw(cx).clear(cx);
                        })
                        .unwrap();
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(100))
                        .await;
                }
                window
                    .update(cx, |v, _, _| {
                        let scroll = &v.terminals.talks.scroll;
                        assert!(scroll.max_offset().y > gpui::px(0.));
                        assert_eq!(scroll.offset().y, -scroll.max_offset().y, "{paragraphs}");
                    })
                    .unwrap();
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#[test]
fn a_busy_agent_takes_queued_prompts_until_double_escape_or_send_now() {
    let host = FakeHost::default();
    let asked = host.clone();
    let told = move || {
        let found = asked.asked().into_iter().filter_map(|c| match c {
            Command::Agent(AgentCommand::Prompt { text, .. }) => Some(format!("prompt {text}")),
            Command::Agent(AgentCommand::Unqueue { at, text, .. }) => {
                Some(format!("unqueue {at} {text}"))
            }
            Command::Agent(AgentCommand::Reclaim { .. }) => Some("reclaim".into()),
            Command::Agent(AgentCommand::Cancel { .. }) => Some("cancel".into()),
            _ => None,
        });
        found.collect::<Vec<_>>()
    };
    let conversation = Arc::new(Conversation {
        phase: Phase::Working,
        queued: vec!["first".into(), "second".into()],
        ..Conversation::default()
    });
    let answers = host.clone();
    gpui_platform::headless().run(move |cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let open = cx.open_window(Default::default(), move |_, cx| {
            cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx))
        });
        cx.spawn(async move |cx| {
            let window = open.await.expect("window");
            let tab = window
                .update(cx, |v, w, cx| {
                    v.adopt_terminals(SavedList::default(), Box::new(answers.clone()), cx);
                    let id = v.add_terminal(cx);
                    v.open_terminal(id, w, cx);
                    v.open_tab_with(Some(Starter::Integrated(Agent::OpenCode)), w, cx);
                    v.terminals.current_tab().unwrap().id
                })
                .unwrap();
            answers.answer([
                Update::Link(Link::Connected),
                Update::State(tab, TabState::Live),
            ]);
            let draw = |cx: &mut gpui::AsyncApp| {
                window.update(cx, |v, _, cx| v.poll_terminals(cx)).unwrap();
                gpui::AnyWindowHandle::from(window)
                    .update(cx, |_, w, cx| {
                        w.refresh();
                        w.draw(cx).clear(cx);
                    })
                    .unwrap();
            };
            draw(cx);
            let later = Conversation {
                queued: vec![],
                reclaimed: vec!["first".into(), "third".into()],
                reclaims: 1,
                ..(*conversation).clone()
            };
            let next = Conversation {
                since: 1,
                ..later.clone()
            };
            answers.answer([Update::Conversation(tab, conversation)]);
            draw(cx);
            cx.background_executor()
                .timer(std::time::Duration::from_millis(100))
                .await;
            window
                .update(cx, |v, _, cx| {
                    let input = v.terminals.talks.prompts[&tab].clone();
                    input.update(cx, |input, cx| input.type_text("third", cx));
                    v.send_prompt(cx);
                    assert_eq!(input.read(cx).text(), "");
                    v.chat_unqueue(tab, 1, cx);
                    // Editing takes it back into the box, after what is there.
                    input.update(cx, |input, cx| input.type_text("draft", cx));
                    assert!(v.chat_edit_queue(cx));
                    // A second edit does not take the place of the one on its way.
                    assert!(v.chat_edit_queue(cx));
                    // Not before the queue lets go of it: it could be on its way.
                    assert_eq!(input.read(cx).text(), "draft");
                })
                .unwrap();
            answers.answer([Update::Conversation(tab, Arc::new(later))]);
            draw(cx);
            window
                .update(cx, |v, _, cx| {
                    let input = v.terminals.talks.prompts[&tab].clone();
                    assert_eq!(input.read(cx).text(), "first\nthird\ndraft");
                    assert!(v.menu_key("escape", cx));
                })
                .unwrap();
            // The next turn starts: the first Escape was not about it.
            answers.answer([Update::Conversation(tab, Arc::new(next))]);
            draw(cx);
            window
                .update(cx, |v, _, cx| assert!(v.menu_key("escape", cx)))
                .unwrap();
            assert_eq!(told(), ["prompt third", "unqueue 1 second", "reclaim"]);
            window
                .update(cx, |v, _, cx| assert!(v.menu_key("escape", cx)))
                .unwrap();
            assert_eq!(told().last().map(String::as_str), Some("cancel"));
            // Stop the turn before it can take the new prompt.
            window.update(cx, |v, _, cx| v.send_now(cx)).unwrap();
            assert_eq!(told(), ["cancel", "prompt first\nthird\ndraft"]);
            window
                .update(cx, |v, _, cx| {
                    // Nothing written and nothing waiting.
                    v.send_now(cx);
                    assert!(told().is_empty());
                    let mut busy = Conversation {
                        phase: Phase::Working,
                        queued: vec!["waiting".into()],
                        ..Conversation::default()
                    };
                    v.terminals.talks.shown = Some((tab, Arc::new(busy.clone())));
                    v.terminals.link = Link::Reconnecting;
                    v.send_now(cx);
                    assert!(told().is_empty());
                    v.terminals.link = Link::Connected;
                    v.terminals.talks.saving.insert(tab, 1);
                    v.send_now(cx);
                    assert!(told().is_empty());
                    v.terminals.talks.saving.remove(&tab);
                    v.send_now(cx);
                    assert_eq!(told(), ["cancel"]);

                    // Opening a local menu clears the box without sending a prompt.
                    let input = v.terminals.talks.prompts[&tab].clone();
                    input.update(cx, |input, cx| input.type_text("/model", cx));
                    v.send_now(cx);
                    assert_eq!(input.read(cx).text(), "");
                    assert!(told().is_empty());

                    busy.queued = vec!["held".into(); pr00fview_core::domain::session::MAX_QUEUED];
                    v.terminals.talks.shown = Some((tab, Arc::new(busy)));
                    input.update(cx, |input, cx| input.type_text("keep", cx));
                    v.send_now(cx);
                    assert_eq!(input.read(cx).text(), "keep");
                    assert!(told().is_empty());
                })
                .unwrap();
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#[test]
fn a_question_is_answered_with_the_keys_and_a_command_is_left_running() {
    use pr00fview_core::domain::session::{Ask, Choice, Question};
    let option = |name: &str| (name.to_owned(), String::new());
    let question = |many| Question {
        text: "Which?".into(),
        options: vec![option("red"), option("blue")],
        many,
    };
    let conversation = Conversation {
        phase: Phase::Working,
        entries: vec![Entry::Tool {
            id: "t".into(),
            title: "Bash · sleep 9".into(),
            state: ToolState::Running,
            since: 0,
            took: None,
        }],
        asks: vec![Ask {
            id: 4,
            title: "AskUserQuestion".into(),
            choices: vec![],
            questions: vec![question(false), question(true)],
        }],
        ..Conversation::default()
    };
    let permission = Conversation {
        asks: vec![Ask {
            id: 5,
            title: "Bash".into(),
            choices: vec![Choice {
                id: "allow".into(),
                name: "Allow once".into(),
                allows: true,
                lasting: false,
            }],
            questions: vec![],
        }],
        ..conversation.clone()
    };
    let host = FakeHost::default();
    let asked = host.clone();
    gpui_platform::headless().run(move |cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let open = cx.open_window(Default::default(), move |_, cx| {
            cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx))
        });
        cx.spawn(async move |cx| {
            let window = open.await.expect("window");
            window
                .update(cx, |v, w, cx| {
                    v.adopt_terminals(SavedList::default(), Box::new(host.clone()), cx);
                    let id = v.add_terminal(cx);
                    v.open_terminal(id, w, cx);
                    v.open_tab_with(Some(Starter::Integrated(Agent::ClaudeCode)), w, cx);
                    let tab = v.terminals.current_tab().unwrap().id;
                    host.answer([
                        Update::Link(Link::Connected),
                        Update::State(tab, TabState::Live),
                        Update::Conversation(tab, Arc::new(conversation)),
                    ]);
                    v.poll_terminals(cx);
                    assert!(v.chat_background(cx));
                    for key in ["down", "enter", "space", "down", "space", "enter"] {
                        assert!(v.menu_key(key, cx), "{key}");
                    }
                    // A permission is allowed only once an arrow chose it.
                    host.answer([Update::Conversation(tab, Arc::new(permission))]);
                    v.poll_terminals(cx);
                    assert!(!v.menu_key("enter", cx));
                    assert!(v.menu_key("down", cx) && v.menu_key("enter", cx));
                })
                .unwrap();
            let told = asked.asked();
            assert!(
                told.iter()
                    .any(|c| matches!(c, Command::Agent(AgentCommand::Background { .. })))
            );
            assert!(told.iter().any(|c| matches!(
                c,
                Command::Agent(AgentCommand::Reply { answers, .. })
                    if answers == &["blue", "red, blue"]
            )));
            assert!(
                told.iter()
                    .any(|c| matches!(c, Command::Agent(AgentCommand::Answer { ask: 5, .. })))
            );
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#[test]
fn dragging_over_a_message_selects_it_and_it_can_be_copied() {
    use gpui::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput};
    let host = FakeHost::default();
    let answers = host.clone();
    let conversation = Arc::new(Conversation {
        entries: vec![Entry::Prompt("alpha ".repeat(200))],
        phase: Phase::Ready,
        ..Conversation::default()
    });
    gpui_platform::headless().run(move |cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let open = cx.open_window(Default::default(), move |_, cx| {
            cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx))
        });
        cx.spawn(async move |cx| {
            let window = open.await.expect("window");
            let tab = window
                .update(cx, |v, w, cx| {
                    v.adopt_terminals(SavedList::default(), Box::new(answers.clone()), cx);
                    let id = v.add_terminal(cx);
                    v.open_terminal(id, w, cx);
                    v.open_tab_with(Some(Starter::Integrated(Agent::OpenCode)), w, cx);
                    v.terminals.current_tab().unwrap().id
                })
                .unwrap();
            answers.answer([
                Update::Link(Link::Connected),
                Update::State(tab, TabState::Live),
            ]);
            let draw = |cx: &mut gpui::AsyncApp| {
                window.update(cx, |v, _, cx| v.poll_terminals(cx)).unwrap();
                gpui::AnyWindowHandle::from(window)
                    .update(cx, |_, w, cx| {
                        w.refresh();
                        w.draw(cx).clear(cx);
                    })
                    .unwrap();
            };
            draw(cx);
            answers.answer([Update::Conversation(tab, conversation)]);
            draw(cx);
            cx.background_executor()
                .timer(std::time::Duration::from_millis(100))
                .await;
            draw(cx);
            let bounds = window
                .update(cx, |v, _, _| v.terminals.talks.scroll.bounds_for_item(0))
                .unwrap()
                .expect("the prompt was painted");
            // In the middle of a text that fills its bubble.
            let from = bounds.center();
            let to = gpui::point(from.x + gpui::px(120.), from.y);
            gpui::AnyWindowHandle::from(window)
                .update(cx, |_, w, cx| {
                    let button = MouseButton::Left;
                    w.dispatch_event(
                        PlatformInput::MouseDown(MouseDownEvent {
                            button,
                            position: from,
                            click_count: 1,
                            ..Default::default()
                        }),
                        cx,
                    );
                    w.dispatch_event(
                        PlatformInput::MouseMove(MouseMoveEvent {
                            position: to,
                            pressed_button: Some(button),
                            ..Default::default()
                        }),
                        cx,
                    );
                    w.dispatch_event(
                        PlatformInput::MouseUp(MouseUpEvent {
                            button,
                            position: to,
                            ..Default::default()
                        }),
                        cx,
                    );
                })
                .unwrap();
            window
                .update(cx, |v, _, cx| {
                    assert!(v.chat_copy(cx));
                    let selected = v.terminals.talks.marked.text();
                    assert!(selected.is_some_and(|text| text.contains("alpha")));
                })
                .unwrap();
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#[test]
fn the_models_are_narrowed_by_typing_and_the_box_keeps_its_text() {
    use pr00fview_core::domain::session::Model;
    let model = |id: &str, name: &str| Model {
        id: id.into(),
        name: name.into(),
        efforts: vec![],
    };
    let conversation = Conversation {
        phase: Phase::Ready,
        models: vec![
            model("default", "Default (Opus)"),
            model("sonnet", "Sonnet"),
            model("haiku", "Haiku"),
        ],
        ..Conversation::default()
    };
    let host = FakeHost::default();
    let asked = host.clone();
    gpui_platform::headless().run(move |cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let open = cx.open_window(Default::default(), move |_, cx| {
            cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx))
        });
        cx.spawn(async move |cx| {
            let window = open.await.expect("window");
            window
                .update(cx, |v, w, cx| {
                    v.adopt_terminals(SavedList::default(), Box::new(host.clone()), cx);
                    let id = v.add_terminal(cx);
                    v.open_terminal(id, w, cx);
                    v.open_tab_with(Some(Starter::Integrated(Agent::ClaudeCode)), w, cx);
                    let tab = v.terminals.current_tab().unwrap().id;
                    host.answer([
                        Update::Link(Link::Connected),
                        Update::State(tab, TabState::Live),
                        Update::Conversation(tab, Arc::new(conversation)),
                    ]);
                    v.poll_terminals(cx);
                    v.chat_menu(crate::ui::terminals::agent_view::Menu::Model, cx);
                    for key in ["h", "a", "i", "x", "backspace"] {
                        let mut stroke = gpui::Keystroke::parse(key).unwrap();
                        stroke.key_char = (key.len() == 1).then(|| key.to_owned());
                        assert!(v.chat_search(&stroke, cx), "{key}");
                    }
                    assert!(v.menu_key("enter", cx));
                })
                .unwrap();
            let told = asked.asked();
            assert!(told.iter().any(|c| matches!(
                c,
                Command::Agent(AgentCommand::Tune { model: Some(model), .. }) if model == "haiku"
            )));
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#[test]
fn a_worker_of_an_integrated_chat_opens_as_a_chat_of_that_agent() {
    with_view(|v, cx| {
        let (host, [(_, first), _]) = overview_of_two(v, cx);
        let folder = PathBuf::from("/w/api-worktrees/feat-x");
        host.answer([Update::Spawn {
            folder: folder.clone(),
            name: "feat/x".into(),
            spawner: Some(first),
            agent: Some(Agent::Pi),
        }]);
        v.poll_terminals(cx);

        let spawned = v.terminals.sessions.all().last().unwrap();
        let tab = spawned.active_tab().id;
        assert_eq!(v.terminals.sessions.integrated_agent(tab), Some(Agent::Pi));
        assert!(
            host.asked()
                .contains(&Command::Agent(AgentCommand::StartProfile {
                    tab,
                    cwd: folder,
                    agent: Agent::Pi,
                    first: None,
                    tuning: Default::default(),
                    resume: None,
                    profile: None,
                }))
        );
    });
}

#[test]
fn the_model_of_a_profile_reaches_an_opencode_chat() {
    with_view(|v, cx| {
        let (host, _) = overview_of_two(v, cx);
        let tuning = pr00fview_core::domain::profile::Tuning {
            model: Some("m".into()),
            effort: None,
        };
        v.terminals.preset = tuning.clone();
        let starter = Starter::Integrated(Agent::OpenCode);
        v.create_terminal(Path::new("/w/api"), Some(starter), None, cx);
        assert!(host.asked().iter().any(|c| matches!(
            c,
            Command::Agent(AgentCommand::StartProfile { tuning: sent, .. }) if *sent == tuning
        )));
    });
}

#[test]
fn a_held_message_to_a_worker_is_sent_relayed_or_kept_as_the_user_says() {
    with_view(|v, cx| {
        let (host, _) = overview_of_two(v, cx);
        let ask = |v: &mut ReviewView, text: Option<&str>, cx: &mut Context<ReviewView>| {
            host.answer([Update::Confirm {
                tab: 2,
                text: text.map(Into::into),
            }]);
            v.poll_terminals(cx);
            assert!(v.terminals.to_worker.is_some());
            host.asked();
        };

        // Cancel is chosen at first.
        ask(v, Some("hi"), cx);
        v.worker_question_key(ModalKey::Press, cx);
        assert!(v.terminals.to_worker.is_none());
        assert_eq!(host.asked(), []);

        ask(v, Some("hi"), cx);
        v.answer_to_worker(Answer::Send, cx);
        assert_eq!(host.asked(), [Command::Enter { tab: 2 }]);

        ask(v, Some("hi"), cx);
        v.worker_question_key(ModalKey::Step(1), cx);
        v.worker_question_key(ModalKey::Press, cx);
        assert_eq!(
            host.asked(),
            [Command::Relay {
                tab: 2,
                text: "hi".into()
            }]
        );
    });
}

#[test]
fn a_prompt_for_a_workers_chat_asks_before_it_leaves() {
    let host = FakeHost::default();
    let answers = host.clone();
    gpui_platform::headless().run(move |cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let open = cx.open_window(Default::default(), move |_, cx| {
            cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx))
        });
        cx.spawn(async move |cx| {
            let window = open.await.expect("window");
            let tab = window
                .update(cx, |v, w, cx| {
                    v.adopt_terminals(SavedList::default(), Box::new(answers.clone()), cx);
                    let boss = v.add_terminal(cx);
                    let spawner = v.terminals.sessions.get(boss).unwrap().active_tab().id;
                    let id = v.add_terminal(cx);
                    v.open_terminal(id, w, cx);
                    v.open_tab_with(Some(Starter::Integrated(Agent::OpenCode)), w, cx);
                    let tab = v.terminals.current_tab().unwrap().id;
                    // Only that tab, as the chat of a worker the first session spawned.
                    let shell = v.terminals.sessions.get(id).unwrap().tabs[0].id;
                    v.terminals.sessions.close_tab(id, shell);
                    v.terminals.sessions.set_spawner(id, spawner);
                    let presence = Presence {
                        agent: Agent::OpenCode,
                        activity: Some(Activity::Done),
                    };
                    v.terminals.agents.insert(spawner, presence);
                    tab
                })
                .unwrap();
            answers.answer([
                Update::Link(Link::Connected),
                Update::State(tab, TabState::Live),
                Update::Conversation(
                    tab,
                    Arc::new(Conversation {
                        phase: Phase::Ready,
                        ..Conversation::default()
                    }),
                ),
            ]);
            window
                .update(cx, |v, _, cx| {
                    v.poll_terminals(cx);
                    answers.asked();
                    let input = v.terminals.talks.prompts[&tab].clone();
                    input.update(cx, |input, cx| input.type_text("careful", cx));
                    v.send_prompt(cx);
                    assert_eq!(input.read(cx).text(), "careful");
                    assert_eq!(answers.asked(), []);
                    v.answer_to_worker(Answer::Send, cx);
                    assert_eq!(input.read(cx).text(), "");
                    assert_eq!(
                        answers.asked(),
                        [Command::Agent(AgentCommand::Prompt {
                            tab,
                            text: "careful".into()
                        })]
                    );

                    input.update(cx, |input, cx| input.type_text("again", cx));
                    v.send_prompt(cx);
                    v.answer_to_worker(Answer::Orchestrator, cx);
                    assert_eq!(
                        answers.asked(),
                        [Command::Relay {
                            tab,
                            text: "again".into()
                        }]
                    );
                    // Kept until the orchestrator has it.
                    assert_eq!(input.read(cx).text(), "again");
                    answers.answer([Update::Relayed(tab)]);
                    v.poll_terminals(cx);
                    assert_eq!(input.read(cx).text(), "");

                    answers.answer([Update::Conversation(
                        tab,
                        Arc::new(Conversation {
                            phase: Phase::Working,
                            ..Conversation::default()
                        }),
                    )]);
                    v.poll_terminals(cx);
                    answers.asked();
                    input.update(cx, |input, cx| input.type_text("interrupt", cx));
                    v.send_now(cx);
                    assert_eq!(answers.asked(), []);
                    v.answer_to_worker(Answer::Cancel, cx);
                    assert_eq!(answers.asked(), []);
                    v.send_prompt(cx);
                    v.answer_to_worker(Answer::Send, cx);
                    let prompt = Command::Agent(AgentCommand::Prompt {
                        tab,
                        text: "interrupt".into(),
                    });
                    assert_eq!(answers.asked(), std::slice::from_ref(&prompt));

                    input.update(cx, |input, cx| input.type_text("interrupt", cx));
                    v.send_now(cx);
                    assert_eq!(answers.asked(), []);
                    v.answer_to_worker(Answer::Send, cx);
                    assert_eq!(
                        answers.asked(),
                        [Command::Agent(AgentCommand::Cancel { tab }), prompt]
                    );
                })
                .unwrap();
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#[test]
fn compacting_takes_a_second_click_within_two_seconds() {
    let host = FakeHost::default();
    let answers = host.clone();
    gpui_platform::headless().run(move |cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        view.update(cx, |v, cx| {
            v.adopt_terminals(SavedList::default(), Box::new(answers.clone()), cx);
            answers.asked();
            // The first click only asks, and a click elsewhere takes the question back.
            v.compact_click(1, cx);
            assert!(v.asks_to_compact(1));
            assert!(!v.asks_to_compact(2));
            v.forget_compact(cx);
            assert!(!v.asks_to_compact(1));
            v.compact_click(1, cx);
            assert_eq!(answers.asked(), []);
            v.compact_click(1, cx);
            assert!(!v.asks_to_compact(1));
            assert_eq!(
                answers.asked(),
                [Command::Agent(AgentCommand::Prompt {
                    tab: 1,
                    text: "/compact".into()
                })]
            );
            v.compact_click(1, cx);
        });
        cx.spawn(async move |cx| {
            let executor = cx.background_executor().clone();
            executor.timer(std::time::Duration::from_millis(1000)).await;
            view.update(cx, |v, _| assert!(v.asks_to_compact(1)));
            executor.timer(std::time::Duration::from_millis(1500)).await;
            view.update(cx, |v, _| assert!(!v.asks_to_compact(1)));
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#[test]
fn a_debugger_has_terminals_apart_and_is_marked_while_it_holds_one() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        v.adopt_terminals(SavedList::default(), Box::new(host.clone()), cx);
        host.answer([Update::Link(Link::Connected)]);
        v.poll_terminals(cx);
        v.root = Some("/work/app".into());
        let folder = Path::new("/work/app");
        let (run, _) = v.command_tab(folder, "cargo run", cx).unwrap();
        assert!(!v.debugging());
        let (debug, _) = v.debug_tab(folder, "gdb app", cx).unwrap();
        let shared = v.terminals.sessions.get(v.terminals.selected.unwrap());
        assert_eq!(shared.unwrap().name, "app · debug");
        assert_eq!(v.terminals.sessions.len(), 2);
        assert_eq!(v.terminals.dock_tab, Some(debug));
        for tab in [run, debug] {
            v.terminals.sessions.set_state(tab, TabState::Live);
        }
        assert!(v.debugging());
        // Back at the prompt: the debugger is over.
        host.answer([Update::Free(debug, Some(folder.into()))]);
        v.poll_terminals(cx);
        assert!(!v.debugging());
        let (again, typed) = v.debug_tab(folder, "gdb app", cx).unwrap();
        assert_eq!(again, debug);
        assert!(typed.reused);
    });
}

#[test]
fn only_an_approved_declared_debugger_is_typed_into_a_terminal() {
    with_view(|v, cx| {
        let (host, _) = connected(v, cx);
        let entry = |id, label: &str, kind, approved| CommandEntry {
            declaration: Declaration {
                allow_args: false,
                args: Vec::new(),
                id,
                folder: "terminals".into(),
                label: label.into(),
                command: format!("gdb {label}"),
                overrides: false,
                kind,
                approved,
                longest: None,
                last: None,
            },
            run: None,
            log: None,
            tabs: None,
        };
        let listed = vec![
            entry(1, "yes", Kind::Debug, true),
            entry(2, "no", Kind::Debug, false),
            entry(3, "run", Kind::Run, true),
        ];
        host.answer([Update::Commands(listed, Limit::default())]);
        v.poll_terminals(cx);
        let line = |label| v.debugger_line(Path::new("terminals"), label);
        assert_eq!(line("yes").as_deref(), Some("gdb yes"));
        assert_eq!(line("no"), None);
        assert_eq!(line("run"), None);
    });
}

#[test]
fn one_task_is_unfolded_and_it_follows_the_window_on_screen() {
    use pr00fview_core::domain::task_list::TaskList;
    with_view(|v, cx| {
        let (_, [(first, _), (web, _)]) = connected(v, cx);
        let other = v.terminals.sessions.create(Path::new("/w/other"));
        v.terminals.sessions.set_spawner(web, first);
        v.terminals.sessions.set_spawner(other, first);
        let project = PathBuf::from("/w/api");
        let mut list = TaskList::default();
        list.add("web", Some("1"), Some("feat/x"));
        list.add("web too", Some("1"), Some("feat/x"));
        list.add("other", Some("1"), Some("feat/y"));
        list.add("nobody", Some("1"), None);
        let places = [
            at("/w/api", "/w/api", "main"),
            at("/w/api", "/w/web", "feat/x"),
            at("/w/api", "/w/other", "feat/y"),
        ];
        v.show_terminal(first, cx);
        v.assume_tasks(&places, &project, list);
        // Unfolded, and highlighted as the task of the window on screen.
        let seen = |v: &ReviewView| {
            (1..=4)
                .map(|id| (id, v.task_focus(&project, id)))
                .filter(|(_, (open, lit))| *open || *lit)
                .collect::<Vec<_>>()
        };
        let lit = |id| vec![(id, (true, true))];
        v.follow_window();
        assert_eq!(seen(v), []);

        // A press unfolds the task and shows its worker; only one is unfolded.
        assert!(v.press_task(&project, 3, cx));
        assert_eq!(v.terminals.selected, Some(other));
        assert_eq!(seen(v), lit(3));
        assert!(v.press_task(&project, 2, cx));
        assert_eq!(v.terminals.selected, Some(web));
        assert_eq!(seen(v), lit(2));
        // Nothing moved, so the pressed one stays over the first of its window.
        v.sync_terminals();
        assert_eq!(seen(v), lit(2));

        // A window of no task folds; returning unfolds and highlights its task.
        v.show_terminal(first, cx);
        assert_eq!(seen(v), []);
        v.show_terminal(web, cx);
        assert_eq!(seen(v), lit(1));

        // Folded by hand, it stays folded while the window does not change.
        v.toggle_task((project.clone(), 1), cx);
        v.sync_terminals();
        assert_eq!(seen(v), []);

        // One without a worker unfolds alone and is not highlighted.
        v.show_terminal(other, cx);
        assert!(!v.press_task(&project, 4, cx));
        assert_eq!(seen(v), [(4, (true, false))]);
        assert_eq!(v.terminals.selected, Some(other));
    });
}

/// `with_workers` plus a worker of a worker and an unrelated terminal. Returns the host, the
/// orchestrator, its workers and the unrelated one.
fn with_nested_workers(
    v: &mut ReviewView,
    cx: &mut Context<ReviewView>,
) -> (FakeHost, u64, Vec<u64>, u64) {
    let (host, orchestrator, worker) = with_workers(v, cx);
    let spawner = v.terminals.sessions.get(worker).unwrap().active_tab().id;
    let nested = v.terminals.sessions.create(Path::new("/w/api"));
    v.terminals.sessions.set_spawner(nested, spawner);
    let tab = v.terminals.sessions.get(nested).unwrap().active_tab().id;
    say(v, &host, tab, Activity::Working, cx);
    let other = v.terminals.sessions.create(Path::new("/w/web"));
    host.asked();
    let workers = v.terminals.sessions.workers(orchestrator);
    assert_eq!(workers.len(), 3);
    (host, orchestrator, workers, other)
}

fn listed(v: &ReviewView) -> Vec<u64> {
    v.terminals.sessions.all().iter().map(|s| s.id).collect()
}

#[test]
fn closing_an_orchestrator_always_asks_and_takes_its_workers() {
    with_view(|v, cx| {
        crate::language::Language::English.select();
        let (host, orchestrator, workers, other) = with_nested_workers(v, cx);
        v.terminals.close_without_asking = true;
        let before = listed(v);
        let only = v
            .terminals
            .sessions
            .get(orchestrator)
            .unwrap()
            .active_tab()
            .id;

        // The row, and the only tab of the bar or the shortcut.
        for by_tab in [false, true] {
            match by_tab {
                true => v.close_tab(only, cx),
                false => v.request_close_terminal(orchestrator, cx),
            }
            assert_eq!(v.terminals.closing, Some(orchestrator));
            assert_eq!(
                v.close_answers(),
                [CloseAnswer::Cancel, CloseAnswer::Accept]
            );
            assert_eq!(v.workers_warning(orchestrator).unwrap(), (3, 2));
            v.answer_close(CloseAnswer::Cancel, cx);
            assert_eq!(listed(v), before);
            assert_eq!(host.asked(), []);
        }

        v.show_terminal(workers[0], cx);
        host.asked();
        v.request_close_terminal(orchestrator, cx);
        v.answer_close(CloseAnswer::Accept, cx);
        assert_eq!(listed(v), [other]);
        assert_eq!(v.terminals.selected, Some(other));
        let closed = host.asked();
        let closed = closed.iter().filter(|c| matches!(c, Command::Close { .. }));
        assert_eq!(closed.count(), 4);
    });
}

#[test]
fn a_pinned_worker_stays_when_its_orchestrator_closes() {
    with_view(|v, cx| {
        let (_, orchestrator, workers, other) = with_nested_workers(v, cx);
        let pinned = v
            .terminals
            .sessions
            .get(workers[0])
            .unwrap()
            .active_tab()
            .id;
        v.toggle_pin(WindowRef::Tab(pinned), cx);

        v.request_close_terminal(orchestrator, cx);
        assert_eq!(v.workers_warning(orchestrator).unwrap().0, 2);
        v.answer_close(CloseAnswer::Accept, cx);

        assert_eq!(listed(v), [workers[0], other]);
    });
}

#[test]
fn a_question_about_tabs_does_not_take_an_orchestrator_without_warning() {
    with_view(|v, cx| {
        let (host, orchestrator, _, _) = with_nested_workers(v, cx);
        // The tab that spawned the workers is the one asked about.
        let spawner = v
            .terminals
            .sessions
            .get(orchestrator)
            .unwrap()
            .active_tab()
            .id;
        say(v, &host, spawner, Activity::Working, cx);
        let spare = agent_tab(v, &host, orchestrator, Activity::Done, cx);
        v.close_tab(spawner, cx);
        // The other tab goes while the question is open.
        v.close_tab(spare, cx);
        let before = listed(v);

        v.answer_close(CloseAnswer::Accept, cx);

        assert_eq!(listed(v), before);
        assert_eq!(v.terminals.closing, Some(orchestrator));
        assert!(v.terminals.closing_tabs.is_empty());
    });
}

#[test]
fn bulk_close_leaves_an_orchestrator_to_be_closed_by_itself() {
    with_view(|v, cx| {
        let (_, orchestrator, _, other) = with_nested_workers(v, cx);
        v.terminals.close_without_asking = true;

        let ids = vec![orchestrator, other];
        v.close_group((false, PathBuf::from("/w/api")), ids, cx);

        assert!(listed(v).contains(&orchestrator));
        assert!(!listed(v).contains(&other));
    });
}

type ChatWindow = gpui::WindowHandle<ReviewView>;

/// Paints the window. Not from inside an update of the view, which painting updates.
fn draw_chat(window: ChatWindow, cx: &mut gpui::AsyncApp) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, w, cx| {
            w.refresh();
            w.draw(cx).clear(cx);
        })
        .unwrap();
}

/// Runs `check` on a window showing an integrated chat of `agent` with `conversation`,
/// given the box for the next prompt.
fn with_chat(
    agent: Agent,
    conversation: Conversation,
    check: impl FnOnce(ChatWindow, &mut gpui::AsyncApp, gpui::Entity<crate::ui::editor::Editor>)
    + 'static,
) -> FakeHost {
    with_chat_of(&Default::default(), agent, conversation, check)
}

/// [`with_chat`], whose service the check can make say more through `service`.
fn with_chat_of(
    service: &std::sync::OnceLock<FakeHost>,
    agent: Agent,
    conversation: Conversation,
    check: impl FnOnce(ChatWindow, &mut gpui::AsyncApp, gpui::Entity<crate::ui::editor::Editor>)
    + 'static,
) -> FakeHost {
    let host = FakeHost::default();
    let answers = host.clone();
    let _ = service.set(host.clone());
    gpui_platform::headless().run(move |cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let open = cx.open_window(Default::default(), move |_, cx| {
            cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx))
        });
        cx.spawn(async move |cx| {
            let window = open.await.expect("window");
            let tab = window
                .update(cx, |v, w, cx| {
                    v.adopt_terminals(SavedList::default(), Box::new(answers.clone()), cx);
                    let id = v.add_terminal(cx);
                    v.open_terminal(id, w, cx);
                    v.open_tab_with(Some(Starter::Integrated(agent)), w, cx);
                    v.terminals.current_tab().unwrap().id
                })
                .unwrap();
            answers.answer([
                Update::Link(Link::Connected),
                Update::State(tab, TabState::Live),
                Update::Conversation(tab, Arc::new(conversation)),
            ]);
            let input = window
                .update(cx, |v, _, cx| {
                    v.poll_terminals(cx);
                    v.terminals.talks.prompts[&tab].clone()
                })
                .unwrap();
            draw_chat(window, cx);
            check(window, cx, input);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    host
}

#[test]
fn undo_turns_to_an_older_prompt_and_takes_the_conversation_back() {
    let conversation = Conversation {
        entries: vec![
            Entry::Prompt("one\n\n[Pr00fview] Parallel planning is off.".into()),
            Entry::Prompt("two".into()),
        ],
        checkpoints: vec![(0, "a".into()), (1, "b".into())],
        phase: Phase::Ready,
        ..Conversation::default()
    };
    let answers: Arc<std::sync::OnceLock<FakeHost>> = Default::default();
    let shown = conversation.clone();
    let service = answers.clone();
    let host = with_chat_of(
        &answers,
        Agent::ClaudeCode,
        conversation,
        move |window, cx, input| {
            // What the service shows next.
            let draw = move |c: &Conversation, cx: &mut gpui::AsyncApp| {
                let tab = window
                    .update(cx, |v, _, _| v.terminals.current_tab().unwrap().id)
                    .unwrap();
                let update = Update::Conversation(tab, Arc::new(c.clone()));
                service.get().unwrap().answer([update]);
                window.update(cx, |v, _, cx| v.poll_terminals(cx)).unwrap();
                draw_chat(window, cx);
            };
            let press = |key: &str, cx: &mut gpui::AsyncApp| {
                let taken = window.update(cx, |v, _, cx| v.menu_key(key, cx)).unwrap();
                draw_chat(window, cx);
                taken
            };
            let open = |cx: &mut gpui::AsyncApp| {
                input.update(cx, |input, cx| input.type_text("/undo", cx));
                assert!(press("enter", cx));
                assert_eq!(input.read_with(cx, |input, _| input.text().to_owned()), "");
            };
            open(cx);
            assert!(press("escape", cx));
            assert!(!press("enter", cx), "Esc closed it");
            open(cx);
            for key in ["up", "up", "down", "up", "enter"] {
                assert!(press(key, cx), "{key}");
            }
            let text = |cx: &mut gpui::AsyncApp| input.read_with(cx, |i, _| i.text().to_owned());
            assert_eq!(text(cx), "", "not before the agent went back");
            // Written while the agent is asked, which then refuses.
            input.update(cx, |input, cx| input.type_text("draft", cx));
            let mut refused = shown.clone();
            refused
                .entries
                .push(Entry::Notice("Could not go back".into()));
            draw(&refused, cx);
            assert_eq!(text(cx), "draft");
            // Asked again, it goes back: what was written stays after the prompt.
            input.update(cx, |input, cx| input.reset("", cx));
            open(cx);
            assert!(press("up", cx));
            assert!(press("enter", cx));
            input.update(cx, |input, cx| input.type_text("draft", cx));
            let back = Conversation {
                rewinds: 1,
                phase: Phase::Ready,
                ..Conversation::default()
            };
            draw(&back, cx);
            assert_eq!(text(cx), "one\ndraft");
        },
    );
    let told = host.asked();
    let back = told.iter().filter_map(|c| match c {
        Command::Agent(AgentCommand::Rewind { at, .. }) => Some(*at),
        _ => None,
    });
    assert_eq!(back.collect::<Vec<_>>(), [0, 0]);
}

#[test]
fn undo_turns_without_the_box_and_offers_only_what_the_user_wrote() {
    let conversation = Conversation {
        entries: vec![
            Entry::Prompt("one".into()),
            Entry::Prompt("two".into()),
            Entry::Prompt("[Pr00fview] The worker reported.".into()),
        ],
        checkpoints: vec![(0, "a".into()), (1, "b".into()), (2, "c".into())],
        phase: Phase::Ready,
        ..Conversation::default()
    };
    let host = with_chat(Agent::ClaudeCode, conversation, |window, cx, input| {
        input.update(cx, |input, cx| input.type_text("/undo", cx));
        window
            .update(cx, |v, w, cx| {
                assert!(v.menu_key("enter", cx));
                w.focus(&v.focus, cx);
            })
            .unwrap();
        draw_chat(window, cx);
        for key in ["up", "down", "enter"] {
            let press = gpui::KeystrokeEvent {
                keystroke: gpui::Keystroke::parse(key).unwrap(),
                input_preference: gpui::InputPreference::KeyBindings,
                action: None,
                context_stack: Vec::new(),
            };
            window
                .update(cx, |v, w, cx| v.intercept(&press, w, cx))
                .unwrap();
            draw_chat(window, cx);
        }
    });
    let told = host.asked();
    let back = told.iter().filter_map(|c| match c {
        Command::Agent(AgentCommand::Rewind { at, .. }) => Some(*at),
        _ => None,
    });
    assert_eq!(back.collect::<Vec<_>>(), [1]);
}

#[test]
fn undo_says_when_the_agent_cannot_go_back() {
    let conversation = Conversation {
        entries: vec![Entry::Prompt("one".into())],
        phase: Phase::Ready,
        ..Conversation::default()
    };
    with_chat(Agent::OpenCode, conversation, |window, cx, input| {
        input.update(cx, |input, cx| input.type_text("/undo", cx));
        window
            .update(cx, |v, _, cx| {
                assert!(v.menu_key("enter", cx));
                let said = v.notice.as_deref().unwrap_or_default();
                assert!(
                    said.contains("go back") || said.contains("volver"),
                    "{said}"
                );
            })
            .unwrap();
    });
}

#[test]
fn a_press_anywhere_over_the_chat_box_places_the_caret_and_a_drag_selects() {
    use gpui::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput};
    let conversation = Conversation {
        phase: Phase::Ready,
        ..Conversation::default()
    };
    with_chat(Agent::ClaudeCode, conversation, |window, cx, input| {
        input.update(cx, |input, cx| input.type_text("hello world", cx));
        draw_chat(window, cx);
        let bounds = input.read_with(cx, |input, _| input.text_at().0);
        let selected = |cx: &mut gpui::AsyncApp| input.read_with(cx, |input, _| input.text_at().1);
        let send = |event: PlatformInput, cx: &mut gpui::AsyncApp| {
            gpui::AnyWindowHandle::from(window)
                .update(cx, |_, w, cx| {
                    w.dispatch_event(event, cx);
                })
                .unwrap();
        };
        let down = |position| {
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position,
                click_count: 1,
                ..Default::default()
            })
        };
        let up = |position| {
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position,
                ..Default::default()
            })
        };
        let px = gpui::px;
        // The attach button keeps its press: the caret stays at the end.
        let button = gpui::point(bounds.left() - px(21.), bounds.center().y);
        send(down(button), cx);
        assert_eq!(selected(cx), 11..11);
        send(up(bounds.origin), cx);
        // The padding above the text. The box gets the keys back and keeps them.
        window.update(cx, |v, w, cx| w.focus(&v.focus, cx)).unwrap();
        draw_chat(window, cx);
        let above = gpui::point(bounds.left(), bounds.top() - px(7.));
        send(down(above), cx);
        send(up(above), cx);
        assert_eq!(selected(cx), 0..0);
        let keys = window
            .update(cx, |_, w, cx| input.focus_handle(cx).is_focused(w))
            .unwrap();
        assert!(keys, "the box keeps the keys");
        // The padding under it, dragged to the right.
        let below = gpui::point(bounds.left(), bounds.bottom() + px(7.));
        let to = gpui::point(bounds.right() - px(1.), below.y);
        send(down(below), cx);
        let drag = MouseMoveEvent {
            position: to,
            pressed_button: Some(MouseButton::Left),
            ..Default::default()
        };
        send(PlatformInput::MouseMove(drag), cx);
        send(up(to), cx);
        assert_eq!(selected(cx), 0..11);
    });
}

#[test]
fn restore_chats_uses_the_saved_profile_even_for_legacy_opencode_tabs() {
    for agent in Agent::ALL {
        with_view(move |v, cx| {
            let host = FakeHost::default();
            let (mut list, [(_, tab), _]) = stored_chat();
            list.sessions.set_integrated_agent(tab, agent);
            list.sessions.set_conversation(tab, Some("abc".into()));
            v.adopt_terminals(list, Box::new(host.clone()), cx);
            host.asked();
            host.answer([Update::Link(Link::Connected), Update::Snapshot(vec![])]);
            v.poll_terminals(cx);
            assert!(
                host.asked()
                    .contains(&Command::Agent(AgentCommand::StartProfile {
                        tab,
                        cwd: "/w/api".into(),
                        agent,
                        first: None,
                        tuning: Default::default(),
                        resume: Some(Resume {
                            session: "abc".into(),
                            worker: false
                        }),
                        profile: None,
                    }))
            );
        });
    }
}

#[test]
fn a_task_is_read_from_its_menu_and_from_the_history() {
    use pr00fview_core::domain::task_list::TaskList;
    with_view(|v, cx| {
        let project = PathBuf::from("/w/api");
        let mut list = TaskList::default();
        list.add("done long ago", Some("1"), None);
        list.add("waits", Some("2"), None);
        list.finish(1);
        v.assume_tasks(&[at("/w/api", "/w/api", "main")], &project, list);

        v.open_task_menu(project.clone(), 2, Default::default(), cx);
        assert!(v.task_popup_open());
        v.open_task_details(project.clone(), 2, cx);
        assert_eq!(v.detailed_task().map(|t| t.title.as_str()), Some("waits"));
        v.close_task_popup(cx);
        assert!(!v.task_popup_open());

        v.open_task_history(project.clone(), cx);
        let ids = |v: &ReviewView, cx: &gpui::App| -> Vec<u64> {
            v.history_tasks(cx).iter().map(|t| t.id).collect()
        };
        assert_eq!(ids(v, cx), [2, 1]);
        let field = v.nav.field(Field::TaskHistory).clone();
        field.update(cx, |input, cx| input.type_text("long", cx));
        assert_eq!(ids(v, cx), [1]);
        // Reading one from the history comes back to it when closed.
        v.open_task_details(project.clone(), 1, cx);
        assert_eq!(v.detailed_task().map(|t| t.id), Some(1));
        assert!(v.task_popup_key("enter", cx));
        assert!(v.task_popup_key("escape", cx));
        assert!(v.detailed_task().is_none());
        assert_eq!(ids(v, cx), [1]);
        assert!(!v.task_popup_key("a", cx));
        assert!(v.task_popup_key("escape", cx));
        assert!(!v.task_popup_open());
        // Opened again, the search starts empty.
        v.open_task_history(project.clone(), cx);
        assert_eq!(ids(v, cx), [2, 1]);
    });
}

/// Entries of two projects: `terminals` is the first session's, `/elsewhere` another one.
fn listed_commands(v: &mut ReviewView, host: &FakeHost, cx: &mut Context<ReviewView>) -> [u64; 2] {
    let (first, second) = (
        v.terminals.sessions.all()[0].clone(),
        &v.terminals.sessions.all()[1],
    );
    let second = second.clone();
    let project = first.cwd.clone();
    let place =
        |worktree: &Path, project: &Path| pr00fview_core::domain::terminal_overview::Place {
            project: project.into(),
            worktree: worktree.into(),
            branch: None,
        };
    let sibling = PathBuf::from("/sibling-worktree");
    let other = PathBuf::from("/elsewhere");
    let places = [
        place(&first.cwd, &project),
        place(&second.cwd, &project),
        place(&sibling, &project),
        place(&other, &other),
    ];
    v.assume_tasks(&places, &project, Default::default());
    let (mine, theirs) = (first.tabs[0].id, second.tabs[0].id);
    let used = |id, folder: &Path, approved, tabs: &[u64]| {
        let mut entry = idle_command(id, "test", None);
        entry.declaration.folder = folder.into();
        entry.declaration.approved = approved;
        entry.tabs = Some(tabs.to_vec());
        entry
    };
    let entries = [
        used(1, &first.cwd, true, &[mine]),
        used(2, &sibling, true, &[theirs]),
        used(3, &other, true, &[mine, theirs]),
        used(4, &sibling, false, &[]),
        used(5, &other, false, &[mine]),
    ];
    hear(v, host, &entries, cx);
    [first.id, second.id]
}

fn ids(entries: Vec<&CommandEntry>) -> Vec<u64> {
    entries.iter().map(|e| e.declaration.id).collect()
}

#[test]
fn the_commands_card_lists_only_what_the_session_on_screen_used() {
    with_view(|v, cx| {
        let (host, _) = connected(v, cx);
        let [first, second] = listed_commands(v, &host, cx);
        v.terminals.selected = Some(first);
        assert_eq!(ids(v.card_commands()), [1]);
        v.terminals.selected = Some(second);
        assert_eq!(ids(v.card_commands()), [2]);
    });
}

#[test]
fn the_permissions_panel_lists_every_command_of_the_project_and_of_no_other() {
    with_view(|v, cx| {
        let (host, _) = connected(v, cx);
        let [first, _] = listed_commands(v, &host, cx);
        v.terminals.selected = Some(first);
        v.terminals.shown = true;
        assert_eq!(ids(v.panel_commands()), [1, 2, 4]);
    });
}

#[test]
fn a_service_that_records_no_use_leaves_the_card_listing_the_whole_project() {
    with_view(|v, cx| {
        let (host, _) = connected(v, cx);
        let [first, _] = listed_commands(v, &host, cx);
        v.terminals.selected = Some(first);
        let mut entries = v.terminals.commands.clone();
        entries.iter_mut().for_each(|e| e.tabs = None);
        hear(v, &host, &entries, cx);
        assert_eq!(ids(v.card_commands()), [1, 2, 4]);
    });
}
