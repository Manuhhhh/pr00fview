//! Integrated agents, their conversation and controls.

use super::*;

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
            until(cx, "the question takes the keys", |cx| {
                window.update(cx, |v, w, cx| v.prompting(w, cx)).unwrap()
            })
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
            until(cx, "the question takes the keys again", |cx| {
                window.update(cx, |v, w, cx| v.prompting(w, cx)).unwrap()
            })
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

#[test]
fn autocompact_sends_one_exact_prompt_after_a_turn() {
    use pr00fview_core::domain::session::Usage;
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
                    let host = FakeHost::default();
                    v.adopt_terminals(SavedList::default(), Box::new(host.clone()), cx);
                    crate::ui::load_preferences(|name| match name {
                        "default-agent" => Ok("claude-acp".into()),
                        "autocompact" => Ok("80".into()),
                        _ => Err(io::ErrorKind::NotFound.into()),
                    });
                    let id = v.add_terminal(cx);
                    let tab = v.terminals.sessions.get(id).unwrap().active_tab().id;
                    v.open_terminal(id, w, cx);
                    host.answer([
                        Update::Link(Link::Connected),
                        Update::State(tab, TabState::Live),
                    ]);
                    v.poll_terminals(cx);
                    host.asked();
                    let mut chat = Conversation {
                        phase: Phase::Ready,
                        usage: Some(Usage {
                            context: 80,
                            window: 100,
                            ..Usage::default()
                        }),
                        ..Conversation::default()
                    };
                    host.answer([Update::Conversation(tab, Arc::new(chat.clone()))]);
                    v.poll_terminals(cx);
                    assert!(host.asked().is_empty());
                    for prompt in ["hello", "/compact"] {
                        assert!(chat.prompt(prompt));
                        let working = Arc::new(chat.clone());
                        chat.phase = Phase::Ready;
                        chat.ran = true;
                        let ready = Arc::new(chat.clone());
                        for snapshot in [
                            working.clone(),
                            ready.clone(),
                            ready.clone(),
                            working,
                            ready,
                        ] {
                            host.answer([Update::Conversation(tab, snapshot)]);
                            v.poll_terminals(cx);
                        }
                    }
                    assert_eq!(
                        host.asked(),
                        [Command::Agent(AgentCommand::Prompt {
                            tab,
                            text: "/compact".into()
                        })]
                    );
                    crate::ui::load_preferences(|_| Err(io::ErrorKind::NotFound.into()));
                })
                .unwrap();
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

/// The statistics are opened from the keyboard and closed with Escape.
#[test]
fn tokens_command_opens_the_statistics_and_escape_closes_them() {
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
                    let host = FakeHost::default();
                    v.adopt_terminals(SavedList::default(), Box::new(host.clone()), cx);
                    crate::ui::load_preferences(|name| match name {
                        "default-agent" => Ok("claude-acp".into()),
                        _ => Err(io::ErrorKind::NotFound.into()),
                    });
                    let id = v.add_terminal(cx);
                    let tab = v.terminals.sessions.get(id).unwrap().active_tab().id;
                    v.open_terminal(id, w, cx);
                    host.answer([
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
                    v.poll_terminals(cx);
                    tab
                })
                .unwrap();
            gpui::AnyWindowHandle::from(window)
                .update(cx, |_, w, cx| {
                    w.refresh();
                    w.draw(cx).clear(cx);
                })
                .unwrap();
            window
                .update(cx, |v, _, cx| {
                    let input = v.terminals.talks.prompts[&tab].clone();
                    input.update(cx, |input, cx| input.type_text("/tokens", cx));
                    assert!(v.menu_key("enter", cx));
                    assert_eq!(input.read(cx).text(), "");
                    assert!(v.menu_key("escape", cx));
                    assert!(!v.menu_key("escape", cx));
                    cx.quit();
                })
                .unwrap();
        })
        .detach();
    });
}
