//! Starting a session and the bar of files.

use super::*;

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
            until(cx, "the first prompt is typed", |cx| {
                let typed = |v: &mut ReviewView| !v.terminals.sessions.all().is_empty();
                window.update(cx, |v, _, _| typed(v)).unwrap()
            })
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
            until(cx, "the missing folder is reported", |cx| {
                window.update(cx, |v, _, _| v.notice.is_some()).unwrap()
            })
            .await;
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
            until(cx, "the lost service is reported", |cx| {
                window.update(cx, |v, _, _| v.notice.is_some()).unwrap()
            })
            .await;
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
            until(cx, "the session is started", |cx| {
                window
                    .update(cx, |v, _, _| v.terminals.sessions.all().len() == 1)
                    .unwrap()
            })
            .await;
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
