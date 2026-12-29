//! Closing orchestrators and their nested workers.

use super::*;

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
