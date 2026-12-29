//! Queued prompts, questions, selection and models of a chat.

use super::*;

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
            until(cx, "the tab has its prompt box", |cx| {
                let has = |v: &mut ReviewView| v.terminals.talks.prompts.contains_key(&tab);
                window.update(cx, |v, _, _| has(v)).unwrap()
            })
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
            until(cx, "the prompt is painted", |cx| {
                gpui::AnyWindowHandle::from(window)
                    .update(cx, |_, w, cx| {
                        w.refresh();
                        w.draw(cx).clear(cx);
                    })
                    .unwrap();
                let painted = window.update(cx, |v, _, _| {
                    v.terminals.talks.scroll.bounds_for_item(0).is_some()
                });
                painted.unwrap()
            })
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
