//! Dots, default modes and the icons of tabs.

use super::*;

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
                let cx = cx.clone();
                async move {
                    let mut cx = cx;
                    until(&mut cx, "the menu of the plus is open", |cx| {
                        window
                            .update(cx, |v, _, _| v.new_menu_entries().is_some())
                            .unwrap()
                    })
                    .await;
                }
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
