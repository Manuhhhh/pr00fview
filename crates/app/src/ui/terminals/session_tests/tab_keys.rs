//! Keys and pointer on the tab bar and the terminal.

use super::*;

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
