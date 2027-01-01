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
fn a_selection_applies_to_the_session_and_is_saved_for_restart() {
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
        assert_eq!(stored(), "Cheap");
        assert_eq!(v.unsaved[profiles::SELECTED], "Cheap");

        host.answer(Update::SessionProfile(tab, "Cheap".into()));
        v.poll_terminals(cx);
        assert_eq!(v.profile_in_use(), "Cheap");

        v.select_profile("", cx);
        assert_eq!(stored(), "");
        assert_eq!(v.unsaved[profiles::SELECTED], "");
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
fn without_a_session_on_screen_a_selection_is_still_saved() {
    with_view(|v, cx| {
        set_stored("Old");
        let (host, _) = chat(v, false, cx);
        v.select_profile("Cheap", cx);
        assert!(host.chosen().is_empty());
        assert_eq!(stored(), "Cheap");
        assert_eq!(v.unsaved[profiles::SELECTED], "Cheap");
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

#[test]
fn autocompact_token_fields_follow_the_selected_profile_and_role() {
    with_view(|v, cx| {
        let mut mixed = profile("Mixed");
        mixed.workers.autocompact = Autocompact::Tokens(123456.try_into().unwrap());
        v.show_profiles(Ok(vec![mixed, profile("Other")]), cx);
        v.choose_listed("Mixed".into(), cx);
        let sheet = v.terminals.manage.as_ref().unwrap();
        assert_eq!(sheet.custom, [false, true]);
        assert_eq!(
            sheet.fields[1][Part::Tokens.field()].read(cx).text(),
            "123456"
        );
        assert!(v.manage_profiles(cx).is_some());
        v.set_part(Role::Orchestrator, Part::Compact, Some("tokens".into()), cx);
        v.set_part(Role::Orchestrator, Part::Tokens, Some("0".into()), cx);
        let sheet = v.terminals.manage.as_ref().unwrap();
        assert!(!sheet.busy);
        assert_eq!(sheet.custom, [true, true]);
        v.choose_listed("Other".into(), cx);
        let sheet = v.terminals.manage.as_ref().unwrap();
        assert_eq!(sheet.custom, [false, false]);
        assert_eq!(sheet.fields[1][Part::Tokens.field()].read(cx).text(), "");
    });
}

#[test]
fn autocompact_uses_the_session_model_and_discards_a_stale_turn() {
    use pr00fview_core::domain::session::{Conversation, Phase, Usage};
    gpui_platform::headless().run(move |cx| {
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        services.profiles = || {
            let mut p = profile("Mixed");
            p.orchestrator.tuning.model = Some("opus".into());
            p.orchestrator.autocompact = Autocompact::Tokens(80.try_into().unwrap());
            Ok(vec![p])
        };
        let view = cx.new(|cx| test_view(services, Path::new("profiles"), vec![], cx));
        let (host, tab) = view.update(cx, |v, cx| {
            ai::set_autocompact("");
            let (host, tab) = chat(v, true, cx);
            v.sync_terminals();
            v.terminals.session_profiles.insert(tab, "Mixed".into());
            let mut c = Conversation {
                phase: Phase::Ready,
                usage: Some(Usage {context:80, window:1000, ..Usage::default()}),
                ..Conversation::default()
            };
            c.options.model = Some("opus".into());
            for text in ["first", "second"] {
                assert!(c.prompt(text));
                host.answer(Update::Conversation(tab, Arc::new(c.clone())));
                c.phase = Phase::Ready;
                host.answer(Update::Conversation(tab, Arc::new(c.clone())));
                v.poll_terminals(cx);
            }
            (host, tab)
        });
        stop_after(cx, 200, move |_| {
            let _keep = view;
            let sent = host.sent.lock().unwrap();
            let compactions = sent.iter().filter(|cmd| matches!(cmd, Command::Agent(AgentCommand::Prompt {tab: on, text}) if *on == tab && text == "/compact"));
            assert_eq!(compactions.count(), 1);
        });
    });
}

#[test]
fn chat_compaction_saves_typed_tokens_to_the_session_profile_and_keeps_the_draft() {
    use crate::ui::terminals::agent_view::Menu;
    use pr00fview_core::domain::session::{Conversation, Phase};
    gpui_platform::headless().run(move |cx| {
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        services.edit_profiles = |change| {
            let expected = Autocompact::Tokens(76543.try_into().unwrap());
            assert_eq!(
                change,
                &Change::Compact {
                    name: "Mixed".into(),
                    worker: false,
                    agent: Agent::ClaudeCode,
                    model: Some("opus".into()),
                    limit: expected,
                }
            );
            let mut p = profile("Mixed");
            p.orchestrator.autocompact = expected;
            Ok((vec![p], "Default".into()))
        };
        let view = cx.new(|cx| test_view(services, Path::new("profiles"), vec![], cx));
        view.update(cx, |v, cx| {
            let (host, tab) = chat(v, true, cx);
            v.sync_terminals();
            v.terminals.session_profiles.insert(tab, "Mixed".into());
            v.terminals
                .talks
                .compact_settings
                .replace(vec![profile("Mixed")]);
            let mut c = Conversation {
                phase: Phase::Ready,
                ..Conversation::default()
            };
            c.options.model = Some("opus".into());
            host.answer(Update::Conversation(tab, Arc::new(c)));
            v.poll_terminals(cx);
            let input = v.terminals.talks.prompts[&tab].clone();
            input.update(cx, |e, cx| e.reset("unfinished", cx));
            v.chat_menu(Menu::Compact, cx);
            // Opening the list does not aim Enter at Global.
            assert!(v.menu_key("enter", cx));
            assert!(!v.terminals.talks.compact_settings.saving);
            for key in ["7", "6", "5", "4", "3"] {
                let mut stroke = gpui::Keystroke::parse(key).unwrap();
                stroke.key_char = Some(key.into());
                assert!(v.chat_search(&stroke, cx));
            }
            assert!(v.menu_key("enter", cx));
            assert_eq!(input.read(cx).text(), "unfinished");
            assert!(v.terminals.talks.compact_settings.saving);
        });
        stop_after(cx, 200, move |cx| {
            view.update(cx, |v, cx| {
                assert!(!v.terminals.talks.compact_settings.saving);
                assert_eq!(stored(), "Default");
                v.chat_menu(Menu::Compact, cx);
                // The saved custom value is listed between the 64k and 128k presets.
                assert!(v.menu_key("up", cx));
                v.chat_point(2, cx);
                assert!(v.menu_key("down", cx));
                assert!(v.menu_key("enter", cx));
                assert!(!v.terminals.talks.compact_settings.saving);
                v.chat_menu(Menu::Compact, cx);
                v.chat_point(3, cx);
                assert!(v.menu_key("enter", cx));
                assert!(!v.terminals.talks.compact_settings.saving);
            });
        });
    });
}

#[test]
fn new_agent_shortcuts_launch_the_visible_profile_in_a_session_or_tab() {
    for in_tab in [false, true] {
        gpui_platform::headless().run(move |cx| {
            let mut services = services_with(
                Arc::new(|_| Err(std::io::Error::other("unused"))),
                no_statements().check,
                no_statements().accept,
                no_statements().undo,
            );
            services.profiles = || {
                let mut selected = profile("Coding");
                selected.orchestrator = Setup::plain(Agent::Codex);
                selected.orchestrator.tuning.model = Some("chosen".into());
                selected.orchestrator.tuning.effort = Some("high".into());
                Ok(vec![selected, profile("Other")])
            };
            services.default_profile = || Ok("Other".into());
            set_stored("Other");
            ai::set_default_agent("claude");
            keys::set_stored("new-agent-tab=ctrl-alt-f7");
            let open = cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| test_view(services, Path::new("profiles"), vec![], cx))
            });
            cx.spawn(async move |cx| {
                let window = open.await.unwrap();
                let (host, original) = window
                    .update(cx, |v, w, cx| {
                        let (host, tab) = chat(v, true, cx);
                        v.terminals.session_profiles.insert(tab, "Coding".into());
                        let original = v.terminals.selected;
                        let key = if in_tab {
                            "ctrl-alt-f7"
                        } else {
                            "ctrl-shift-a"
                        };
                        v.intercept(
                            &gpui::KeystrokeEvent {
                                keystroke: gpui::Keystroke::parse(key).unwrap(),
                                input_preference: gpui::InputPreference::KeyBindings,
                                action: None,
                                context_stack: Vec::new(),
                            },
                            w,
                            cx,
                        );
                        (host, original)
                    })
                    .unwrap();
                for _ in 0..100 {
                    if host
                        .sent
                        .lock()
                        .unwrap()
                        .iter()
                        .any(|c| matches!(c, Command::Agent(AgentCommand::StartProfile { .. })))
                    {
                        break;
                    }
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(10))
                        .await;
                }
                window
                    .update(cx, |v, _, cx| {
                        let commands = host.chosen();
                        let [
                            Command::Agent(AgentCommand::StartProfile {
                                agent,
                                profile,
                                tuning,
                                ..
                            }),
                        ] = commands.as_slice()
                        else {
                            panic!("expected a single profiled launch, got {commands:?}");
                        };
                        assert_eq!(*agent, Agent::Codex);
                        assert_eq!(profile.as_deref(), Some("Coding"));
                        assert_eq!(tuning.model.as_deref(), Some("chosen"));
                        assert_eq!(tuning.effort.as_deref(), Some("high"));
                        assert_eq!(v.terminals.selected == original, in_tab);
                        keys::set_stored("");
                        ai::set_default_agent("");
                        set_stored("");
                        cx.quit();
                    })
                    .unwrap();
            })
            .detach();
        });
    }
}

#[test]
fn an_integrated_agent_outside_the_profile_keeps_its_native_compaction() {
    use pr00fview_core::domain::session::{Conversation, Phase, Usage};
    gpui_platform::headless().run(|cx| {
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("unused"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        services.profiles = || {
            let mut coding = profile("Coding");
            coding.orchestrator = Setup::plain(Agent::Codex);
            coding.orchestrator.autocompact = Autocompact::Tokens(50.try_into().unwrap());
            Ok(vec![coding])
        };
        let view = cx.new(|cx| test_view(services, Path::new("profiles"), vec![], cx));
        let host = view.update(cx, |v, cx| {
            ai::set_autocompact("tokens:80");
            let (host, tab) = chat(v, true, cx);
            v.sync_terminals();
            v.terminals.session_profiles.insert(tab, "Coding".into());
            let mut c = Conversation {
                phase: Phase::Ready,
                usage: Some(Usage {
                    context: 100,
                    window: 1000,
                    ..Usage::default()
                }),
                ..Conversation::default()
            };
            assert!(c.prompt("go"));
            host.answer(Update::Conversation(tab, Arc::new(c.clone())));
            c.phase = Phase::Ready;
            host.answer(Update::Conversation(tab, Arc::new(c)));
            v.poll_terminals(cx);
            host
        });
        stop_after(cx, 200, move |_| {
            let _keep = view;
            ai::set_autocompact("");
            assert!(!host.sent.lock().unwrap().iter().any(|cmd| matches!(
                cmd, Command::Agent(AgentCommand::Prompt { text, .. }) if text == "/compact"
            )));
        });
    });
}

#[test]
fn search_text_and_caret_share_the_vertical_center_of_the_field() {
    struct Search(Entity<Editor>);
    impl Render for Search {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .text_size(zpx(12.))
                .line_height(zpx(20.))
                .child(field(&self.0))
        }
    }

    gpui_platform::headless().run(|cx| {
        let input = cx.new(Editor::search_input);
        let search = Search(input.clone());
        let open = cx.open_window(Default::default(), move |w, cx| {
            w.focus(&search.0.focus_handle(cx), cx);
            cx.new(|_| search)
        });
        cx.spawn(async move |cx| {
            let handle: gpui::AnyWindowHandle = open.await.unwrap().into();
            handle
                .update(cx, |_, w, cx| {
                    for text in ["", "dsafa"] {
                        input.update(cx, |e, cx| e.reset(text, cx));
                        w.refresh();
                        w.draw(cx).clear(cx);
                        let (line, _) = input.read(cx).text_at();
                        let offset = f32::from(line.center().y - zpx(13.));
                        assert!(offset.abs() <= 0.5, "vertical offset {offset} for {text:?}");
                    }
                    cx.quit();
                })
                .unwrap();
        })
        .detach();
    });
}
