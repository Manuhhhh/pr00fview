//! The overview panel and its workers.

use super::*;

#[test]
fn a_terminal_chosen_in_the_panel_is_shown_and_the_panel_stays() {
    with_view(|v, cx| {
        let (_, [(first_id, _), _]) = overview_of_two(v, cx);
        v.show_terminal(first_id, cx);
        assert!(v.terminals.shown && v.nav.shows(Panel::Terminals));
        assert_eq!(v.terminals.selected, Some(first_id));
    });
}

#[test]
fn close_finished_ends_idle_shells_and_leaves_working_agents() {
    with_view(|v, cx| {
        let (host, [(_, first), (second_id, _)]) = overview_of_two(v, cx);
        assert_eq!(v.finished_terminals().len(), 1);

        v.close_finished(cx);

        assert_eq!(host.asked(), [Command::Close { tab: first }]);
        assert!(v.terminals.sessions.get(second_id).is_some());
        assert_eq!(v.terminals.sessions.len(), 1);
        assert!(v.nav.shows(Panel::Terminals));
    });
}

#[test]
fn closing_a_group_takes_two_presses_and_leaves_agents_in_progress() {
    with_view(|v, cx| {
        let (host, [(first_id, first), (second_id, _)]) = overview_of_two(v, cx);
        let group = (false, PathBuf::from("/w/api"));
        let ids = vec![first_id, second_id];

        v.close_group(group.clone(), ids.clone(), cx);
        assert_eq!(host.asked(), []);
        v.close_group(group, ids, cx);

        assert_eq!(host.asked(), [Command::Close { tab: first }]);
        assert!(v.terminals.sessions.get(second_id).is_some());
    });
}

#[test]
fn nothing_is_closed_in_bulk_while_reconnecting() {
    with_view(|v, cx| {
        let (host, _) = overview_of_two(v, cx);
        host.answer([Update::Link(Link::Reconnecting)]);
        v.poll_terminals(cx);
        host.asked();

        v.close_finished(cx);

        assert_eq!(host.asked(), []);
        assert_eq!(v.terminals.sessions.len(), 2);
    });
}

#[test]
fn a_spawned_terminal_is_listed_and_started_while_the_shown_one_stays() {
    with_view(|v, cx| {
        let (host, [(first_id, first), _]) = overview_of_two(v, cx);
        v.show_terminal(first_id, cx);
        host.asked();

        let folder = PathBuf::from("/w/api-worktrees/feat-x");
        host.answer([Update::Spawn {
            folder: folder.clone(),
            name: "feat/x".into(),
            spawner: Some(first),
            agent: None,
        }]);
        v.poll_terminals(cx);

        assert_eq!(v.terminals.selected, Some(first_id));
        assert_eq!(v.terminals.sessions.len(), 3);
        let spawned = v.terminals.sessions.all().last().unwrap();
        assert_eq!(
            v.terminals.sessions.orchestrator(spawned.id),
            Some(first_id)
        );
        // Where the side bar is closed it is part of its orchestrator's session.
        assert!(v.terminal_marks().iter().all(|m| m.id != spawned.id));
        assert_eq!((spawned.name.as_str(), &spawned.cwd), ("feat/x", &folder));
        let tab = spawned.active_tab().id;
        assert_ne!(tab, first);
        assert!(host.asked().contains(&Command::Launch { tab, cwd: folder }));
    });
}

#[test]
fn a_dismissed_worker_loses_its_row_and_the_shown_terminal_stays() {
    with_view(|v, cx| {
        let (host, [(first_id, _), (second_id, second)]) = overview_of_two(v, cx);
        v.show_terminal(first_id, cx);
        host.asked();

        host.answer([Update::Dismiss(second)]);
        v.poll_terminals(cx);

        assert!(v.terminals.sessions.get(second_id).is_none());
        assert_eq!(v.terminals.selected, Some(first_id));
        assert!(host.asked().contains(&Command::Close { tab: second }));
    });
}

#[test]
fn dismissing_a_worker_keeps_the_other_tabs_of_its_row() {
    with_view(|v, cx| {
        let (host, [_, (second_id, second)]) = overview_of_two(v, cx);
        let other = v.terminals.sessions.open_tab(second_id).unwrap();
        host.asked();

        host.answer([Update::Dismiss(second)]);
        v.poll_terminals(cx);

        let tabs = &v.terminals.sessions.get(second_id).unwrap().tabs;
        assert_eq!(tabs.iter().map(|t| t.id).collect::<Vec<_>>(), [other]);
        assert!(!host.asked().contains(&Command::Close { tab: other }));
    });
}

#[test]
fn an_orchestrator_says_how_its_workers_are_apart_from_those_that_wait() {
    with_view(|v, cx| {
        crate::language::Language::English.select();
        let (_, orchestrator, worker) = with_workers(v, cx);

        let said = v.worker_summaries();

        assert_eq!(said.len(), 1);
        assert_eq!(
            said[&orchestrator],
            [
                ("1 needs you".to_owned(), true),
                ("1 done".to_owned(), false)
            ]
        );
        assert!(!said.contains_key(&worker));
    });
}

#[test]
fn a_click_anywhere_on_a_shown_orchestrator_collapses_its_workers() {
    with_view(|v, cx| {
        let (_, orchestrator, worker) = with_workers(v, cx);
        v.show_terminal(worker, cx);
        let folded = |v: &crate::ui::ReviewView| v.terminals.sessions.is_folded(orchestrator);

        // The first click only goes to it.
        assert!(!v.row_click_folds(orchestrator));
        v.show_terminal(orchestrator, cx);
        v.click_row_fold(orchestrator, cx);
        assert!(folded(v));
        v.click_row_fold(orchestrator, cx);
        assert!(!folded(v));
        // A terminal that spawned nobody has nothing to collapse.
        v.show_terminal(worker, cx);
        assert!(!v.row_click_folds(worker));
    });
}

#[test]
fn the_closed_side_bar_has_one_initial_per_session_not_per_agent() {
    with_view(|v, cx| {
        crate::language::Language::English.select();
        let (_, orchestrator, worker) = with_workers(v, cx);
        v.show_terminal(orchestrator, cx);
        let amber = crate::ui::theme::ink::amber();

        for collapsed in [false, true] {
            if collapsed {
                v.toggle_workers(orchestrator, cx);
            }
            let marks = v.terminal_marks();
            assert_eq!(marks.len(), 1);
            assert_eq!(marks[0].id, orchestrator);
            assert_eq!(marks[0].name, "api — 1 needs you · 1 done");
            // It signals a worker that waits, listed or not.
            assert_eq!(marks[0].attention, Some(amber));
        }

        // A worker on screen lights the initial of its session, which asks for nothing.
        v.show_terminal(worker, cx);
        let marks = v.terminal_marks();
        assert_eq!((marks.len(), marks[0].selected), (1, true));
        assert_eq!(marks[0].attention, None);
    });
}

#[test]
fn a_task_shows_how_the_worker_on_its_branch_is() {
    use crate::ui::terminals::TaskRow;
    use pr00fview_core::domain::task_list::{TaskList, TaskState};
    with_view(|v, cx| {
        with_workers(v, cx);
        let project = PathBuf::from("/w/api");
        let mut list = TaskList::default();
        list.add("old", Some("0"), None);
        list.finish(1);
        list.add("waits", Some("1"), Some("feat/x"));
        list.add("nobody", Some("1"), Some("main"));
        // The worker that waits for an answer is in /w/web, a plain shell in /w/api.
        let places = [
            at("/w/api", "/w/web", "feat/x"),
            at("/w/api", "/w/plain", "main"),
        ];
        v.assume_tasks(&places, &project, list);
        v.terminals.sessions.create(Path::new("/w/plain"));

        let task = |id, title: &str, state| TaskRow::Task {
            id,
            title: title.into(),
            state,
            running: None,
        };
        assert_eq!(
            v.task_rows(&project),
            [
                TaskRow::Batch("1".into()),
                task(2, "waits", TaskState::NeedsYou),
                task(3, "nobody", TaskState::Pending),
            ]
        );
        assert_eq!(v.task_rows(Path::new("/w/web")), []);
    });
}
