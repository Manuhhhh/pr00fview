//! Undoing, history and the commands card of a chat.

use super::*;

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

#[test]
fn chat_shortcuts_keep_the_draft_and_use_the_same_confirmations() {
    let conversation = Conversation {
        entries: vec![Entry::Prompt("one".into())],
        checkpoints: vec![(0, "a".into())],
        phase: Phase::Ready,
        ..Conversation::default()
    };
    let host = with_chat(Agent::ClaudeCode, conversation, |window, cx, input| {
        window
            .update(cx, |v, w, cx| {
                keys::set_stored("undo-message=ctrl-alt-f7\nreset-chat=ctrl-alt-f8\ncompact-chat=ctrl-alt-f9\nresume-chat=ctrl-alt-f10");
                w.focus(&input.focus_handle(cx), cx);
                input.update(cx, |i, cx| i.type_text("/draft", cx));
                let press = |text: &'static str| gpui::KeystrokeEvent {
                    keystroke: gpui::Keystroke::parse(text).unwrap(),
                    input_preference: gpui::InputPreference::KeyBindings,
                    action: None,
                    context_stack: Vec::new(),
                };
                v.intercept(&press("ctrl-alt-f10"), w, cx);
                // Do not send the draft while the history is loading.
                assert!(v.menu_key("enter", cx));
                assert!(v.menu_key("escape", cx));
                assert_eq!(input.read(cx).text(), "/draft");
                v.intercept(&press("ctrl-alt-f7"), w, cx);
                assert!(v.menu_key("escape", cx));
                v.intercept(&press("ctrl-alt-f9"), w, cx);
                assert!(v.asks_to_compact(v.terminals.current_tab().unwrap().id));
                v.intercept(&press("ctrl-alt-f8"), w, cx);
                assert_eq!(input.read(cx).text(), "/draft");
                keys::set_stored("");
            })
            .unwrap();
    });
    assert!(host.asked().iter().any(|command| matches!(
        command,
        Command::Agent(AgentCommand::Restart { resume: None, .. })
    )));
}
