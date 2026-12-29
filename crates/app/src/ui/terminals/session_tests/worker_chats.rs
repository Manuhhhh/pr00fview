//! Prompts for worker chats, compacting and debuggers.

use super::*;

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
