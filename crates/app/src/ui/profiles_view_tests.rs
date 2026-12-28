//! The footer selection and the Manage profiles view against a fake terminal service.
use super::*;
use crate::ui::editor_regressions::{no_statements, services_with, stop_after, test_view};
use crate::ui::profiles::{EditFailure, set_stored, stored};
use pr00fview_core::{
    domain::{
        profile::{Change, Profile, Refused, Setup, Tuning},
        session::Model,
        terminal::{Sessions, TabState},
    },
    ports::terminal::{AgentCommand, Command, SavedList, TerminalHost, Update},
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
    fn answer(&self, update: Update) {
        self.waiting.lock().unwrap().push(update);
    }

    fn chosen(&self) -> Vec<Command> {
        let sent = std::mem::take(&mut *self.sent.lock().unwrap());
        let mine = |c: &Command| {
            matches!(
                c,
                Command::SessionProfile { .. } | Command::Agent(AgentCommand::StartProfile { .. })
            )
        };
        sent.into_iter().filter(mine).collect()
    }
}

fn with_view(script: impl FnOnce(&mut ReviewView, &mut Context<ReviewView>) + 'static) {
    gpui_platform::headless().run(move |cx| {
        let services = services_with(
            Arc::new(|_| Err(std::io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let view = cx.new(|cx| test_view(services, Path::new("profiles"), vec![], cx));
        view.update(cx, script);
        stop_after(cx, 50, |_| {});
    });
}

/// One stored session with an integrated chat, on screen or not.
fn chat(v: &mut ReviewView, shown: bool, cx: &mut Context<ReviewView>) -> (FakeHost, u64) {
    let host = FakeHost::default();
    let mut sessions = Sessions::default();
    let id = sessions.create(Path::new("/w/api"));
    let tab = sessions.get(id).unwrap().active_tab().id;
    sessions.set_state(tab, TabState::Live);
    sessions.set_integrated_agent(tab, Agent::ClaudeCode);
    let list = SavedList {
        sessions,
        visible: shown.then_some(id),
        close_without_asking: false,
    };
    v.adopt_terminals(list, Box::new(host.clone()), cx);
    v.terminals.selected = Some(id);
    v.terminals.shown = shown;
    host.chosen();
    (host, tab)
}

fn profile(name: &str) -> Profile {
    Profile {
        name: name.into(),
        orchestrator: Setup::plain(Agent::ClaudeCode),
        workers: Setup::plain(Agent::Codex),
    }
}

#[test]
fn a_selection_applies_to_the_session_on_screen_and_leaves_the_default() {
    with_view(|v, cx| {
        set_stored("Old");
        let (host, tab) = chat(v, true, cx);
        v.select_profile("Cheap", cx);
        assert_eq!(
            host.chosen(),
            [Command::SessionProfile {
                tab,
                profile: "Cheap".into()
            }]
        );
        assert_eq!(stored(), "Old");

        host.answer(Update::SessionProfile(tab, "Cheap".into()));
        v.poll_terminals(cx);
        assert_eq!(v.profile_in_use(), "Cheap");
    });
}

#[test]
fn with_a_worker_on_screen_a_selection_applies_to_its_orchestrator() {
    with_view(|v, cx| {
        let (host, tab) = chat(v, true, cx);
        let worker = v.terminals.sessions.create(Path::new("/w/worker"));
        v.terminals.sessions.set_spawner(worker, tab);
        v.terminals.selected = Some(worker);
        v.select_profile("Cheap", cx);
        assert_eq!(
            host.chosen(),
            [Command::SessionProfile {
                tab,
                profile: "Cheap".into()
            }]
        );
    });
}

#[test]
fn without_a_session_on_screen_a_selection_sets_the_default() {
    with_view(|v, cx| {
        set_stored("Old");
        let (host, _) = chat(v, false, cx);
        v.select_profile("Cheap", cx);
        assert!(host.chosen().is_empty());
        assert_eq!(stored(), "Cheap");
        assert_eq!(v.profile_in_use(), "Cheap");
    });
}

#[test]
fn an_orchestrator_is_started_with_its_profile_even_on_opencode_by_default_tuning() {
    with_view(|v, cx| {
        let (host, _) = chat(v, true, cx);
        v.terminals.preset_profile = Some("Cheap".into());
        let starter = ai::Starter::Integrated(Agent::OpenCode);
        v.create_terminal(Path::new("/w/api"), Some(starter), None, cx);
        assert!(matches!(
            host.chosen().as_slice(),
            [Command::Agent(AgentCommand::StartProfile { profile: Some(name), .. })]
                if name == "Cheap"
        ));
    });
}

#[test]
fn a_saved_rename_moves_the_sessions_and_the_default_to_the_new_name() {
    with_view(|v, cx| {
        set_stored("Cheap");
        let (_, tab) = chat(v, true, cx);
        v.terminals.session_profiles.insert(tab, "Cheap".into());
        v.terminals.session_profiles.insert(tab + 1, "Other".into());
        v.show_profiles(Ok(vec![profile("Cheap")]), cx);
        let change = Change::Rename {
            name: "Cheap".into(),
            to: " Thrifty ".into(),
        };
        v.profiles_edited(
            &change,
            Ok((vec![profile("Thrifty")], "Thrifty".into())),
            cx,
        );
        assert_eq!(v.terminals.session_profiles[&tab], "Thrifty");
        assert_eq!(v.terminals.session_profiles[&(tab + 1)], "Other");
        assert_eq!(stored(), "Thrifty");
        let sheet = v.terminals.manage.as_ref().unwrap();
        assert_eq!(sheet.selected(), Some("Thrifty"));
    });
}

#[test]
fn a_refused_name_and_an_unreadable_file_are_told_to_the_user() {
    with_view(|v, cx| {
        v.show_profiles(Ok(vec![profile("Cheap")]), cx);
        let change = Change::Create(profile("Cheap"));
        v.profiles_edited(&change, Err(EditFailure::Refused(Refused::NameTaken)), cx);
        let error = |v: &ReviewView| v.terminals.manage.as_ref().unwrap().error.clone();
        assert!(error(v).is_some_and(|e| e.contains("name") || e.contains("nombre")));

        let broken = std::io::Error::new(std::io::ErrorKind::InvalidData, "line 3");
        v.show_profiles(Err(broken), cx);
        assert!(error(v).is_some_and(|e| e.contains("line 3")));
    });
}

#[test]
fn the_search_matches_name_model_and_effort_and_the_filter_the_orchestrator() {
    let mut cheap = profile("Cheap");
    cheap.workers.tuning = Tuning {
        model: Some("gpt-mini".into()),
        effort: Some("low".into()),
    };
    for found in ["che", "MINI", "low", ""] {
        assert!(matches_search(&cheap, found, None), "{found}");
    }
    assert!(!matches_search(&cheap, "opus", None));
    assert!(matches_search(&cheap, "", Some(Agent::ClaudeCode)));
    assert!(!matches_search(&cheap, "", Some(Agent::Codex)));
}

#[test]
fn choices_come_from_the_catalog_and_keep_what_is_stored() {
    let model = |id: &str, efforts: &[&str]| Model {
        id: id.into(),
        name: id.to_uppercase(),
        efforts: efforts.iter().map(|e| (*e).into()).collect(),
    };
    let models = [model("a", &["low", "high"]), model("b", &["high", "max"])];
    assert!(model_choices(&[], Some("x")).is_empty());
    let ids = |choices: Vec<(Option<String>, String)>| -> Vec<Option<String>> {
        choices.into_iter().map(|(id, _)| id).collect()
    };
    let some = |id: &str| Some(id.to_owned());
    assert_eq!(
        ids(model_choices(&models, Some("gone"))),
        [None, some("a"), some("b"), some("gone")]
    );
    assert_eq!(
        ids(effort_choices(&models, Some("b"), None)),
        [None, some("high"), some("max")]
    );
    assert_eq!(
        ids(effort_choices(&models, None, None)),
        [None, some("low"), some("high"), some("max")]
    );
    assert!(effort_choices(&[model("c", &[])], Some("c"), None).is_empty());
}

#[test]
fn reading_the_list_takes_the_default_another_window_left() {
    gpui_platform::headless().run(|cx| {
        let mut services = services_with(
            Arc::new(|_| Err(std::io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        services.default_profile = || Ok("Thrifty".into());
        set_stored("Cheap");
        let view = cx.new(|cx| test_view(services, Path::new("profiles"), vec![], cx));
        view.update(cx, |v, cx| {
            v.show_profiles(Ok(vec![profile("Cheap")]), cx);
            v.reload_profiles(cx);
        });
        stop_after(cx, 200, move |_| {
            let _alive = view;
            assert_eq!(stored(), "Thrifty");
        });
    });
}
