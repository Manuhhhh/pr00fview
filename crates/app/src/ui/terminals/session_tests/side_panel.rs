//! The panel beside the terminal.

use super::*;

#[test]
fn the_panel_beside_the_terminal_keeps_the_chosen_view_and_lists_the_tasks() {
    use crate::ui::settings;
    use pr00fview_core::domain::task_list::TaskList;
    with_view(|v, cx| {
        let (_, first, second) = with_workers(v, cx);
        let project = PathBuf::from("/w/api");
        let mut list = TaskList::default();
        list.add("waits", Some("1"), None);
        v.assume_tasks(&[at("/w/api", "/w/api", "main")], &project, list);
        v.show_terminal(first, cx);
        assert!(!v.tasks_view());

        v.choose_beside_view(settings::BesideView::Tasks, cx);
        v.show_terminal(second, cx);
        assert!(v.tasks_view());

        v.show_change_beside(0, cx);
        assert_eq!(settings::beside_view(), settings::BesideView::Diff);
        assert!(!v.tasks_view());

        // What was left on the commands is now on the tasks that hold them.
        settings::set_beside_view(Some("commands"));
        assert_eq!(v.beside_view(), settings::BesideView::Tasks);

        crate::ui::load_preferences(|name| match name {
            settings::BESIDE_VIEW => Ok("tasks".into()),
            _ => Err(io::ErrorKind::NotFound.into()),
        });
        assert!(v.tasks_view());
    });
}

#[test]
fn the_sessions_show_in_their_panel_unless_chosen_otherwise() {
    use crate::ui::preferences_view::{Setting, found_settings};
    use crate::ui::settings::{self, SessionsView};
    with_view(|v, cx| {
        let load = |stored: Option<&'static str>| {
            crate::ui::load_preferences(move |name| match (name, stored) {
                (settings::SESSIONS_VIEW, Some(code)) => Ok(code.into()),
                _ => Err(io::ErrorKind::NotFound.into()),
            });
            let chosen = settings::sessions_view();
            (chosen.has_panel(), chosen.has_list())
        };
        assert_eq!(load(None), (true, false));
        assert_eq!(load(Some("unknown")), (true, false));
        assert_eq!(load(Some("list")), (false, true));
        assert_eq!(load(Some("both\n")), (true, true));

        v.choose_sessions_view(SessionsView::List, cx);
        assert_eq!(settings::sessions_view(), SessionsView::List);
        let stored = v.unsaved.get(settings::SESSIONS_VIEW);
        assert_eq!(stored.map(String::as_str), Some("list"));
        assert!(found_settings("sessions").contains(&Setting::SessionsView));
    });
}

#[test]
fn a_session_is_renamed_where_its_row_is_on_screen() {
    use crate::ui::settings::{self, SessionsView};
    with_view(|v, _| {
        v.nav.show_files();
        v.show_session_rows();
        assert!(v.nav.shows(Panel::Terminals));

        settings::set_sessions_view(Some(SessionsView::Both.code()));
        v.nav.show_files();
        v.show_session_rows();
        assert!(v.nav.shows(Panel::Files));
    });
}

#[test]
fn a_task_lists_the_commands_below_the_agents_on_its_branch() {
    use crate::ui::terminals::TaskRow;
    use pr00fview_core::domain::task_list::TaskList;
    with_view(|v, cx| {
        let (host, ids) = connected(v, cx);
        let tab = agent_tab(v, &host, ids[1].0, Activity::Working, cx);
        let project = PathBuf::from("/w/api");
        let mut list = TaskList::default();
        list.add("builds", Some("1"), Some("feat/x"));
        v.assume_tasks(&[at("/w/api", "/w/web", "feat/x")], &project, list);
        let running = |v: &ReviewView| match &v.task_rows(&project)[1] {
            TaskRow::Task { running, .. } => running.clone(),
            row => panic!("{row:?}"),
        };
        assert_eq!(running(v), None);

        // Nothing is asked from a window that is not in front, or with no list on screen.
        v.nav.show_files();
        host.asked();
        v.terminals.window_active = false;
        v.ask_processes();
        v.terminals.window_active = true;
        v.ask_processes();
        assert_eq!(host.asked(), []);

        v.show_terminal(ids[1].0, cx);
        v.terminals.diff.open = true;
        v.choose_beside_view(crate::ui::settings::BesideView::Tasks, cx);
        v.terminals.window_active = false;
        host.asked();
        v.ask_processes();
        assert_eq!(host.asked(), []);
        v.terminals.window_active = true;
        host.asked();
        v.ask_processes();
        assert_eq!(host.asked(), [Command::Processes(vec![ids[1].1, tab])]);
        let process = |depth, command: &str| Process {
            depth,
            command: command.into(),
            elapsed: Default::default(),
            cpu: Default::default(),
        };
        let found = Processes::Running {
            list: vec![process(0, "make test"), process(1, "flint test")],
            helpers: 2,
            more: 0,
        };
        let answer = |found: &Processes| {
            host.answer([Update::Processes(vec![
                (ids[1].1, Processes::NoAgent),
                (tab, found.clone()),
            ])]);
        };
        answer(&found);
        assert!(v.poll_terminals(cx));
        let told = running(v).unwrap();
        assert_eq!((told.commands(), told.list.len()), (1, 2));

        // The window on screen is its worker's, which unfolded it.
        assert_eq!(v.task_focus(&project, 1), (true, true));
        v.toggle_task((project.clone(), 1), cx);

        // Times nobody sees do not redraw the window; what is on screen does.
        let mut later = found.clone();
        if let Processes::Running { list, .. } = &mut later {
            list[0].cpu = Duration::from_secs(1);
            list[0].elapsed = Duration::from_secs(2);
        }
        answer(&later);
        assert!(!v.poll_terminals(cx));
        assert_eq!(running(v).unwrap().list[0].elapsed, Duration::from_secs(2));
        v.toggle_task((project.clone(), 1), cx);
        answer(&found);
        assert!(v.poll_terminals(cx));
        answer(&found);
        assert!(!v.poll_terminals(cx));
        answer(&Processes::NoAgent);
        assert!(v.poll_terminals(cx));
    });
}

#[test]
fn a_command_that_ends_is_marked_and_running_from_the_view_opens_no_list() {
    use crate::ui::{commands::Mark, settings::BesideView};
    with_view(|v, cx| {
        let (host, ids) = connected(v, cx);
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
            run: Some(Progress {
                running: true,
                elapsed: Default::default(),
                overdue: false,
                cpu: None,
            }),
            log: None,
            tabs: None,
        };
        let told = |v: &mut ReviewView, entry: &CommandEntry, cx: &mut Context<ReviewView>| {
            host.answer([Update::Commands(vec![entry.clone()], Limit::default())]);
            v.poll_terminals(cx);
        };
        told(v, &entry, cx);
        assert_eq!(v.footer_mark(Kind::Test), Some(Mark::Running));
        assert_eq!(v.footer_mark(Kind::Build), None);
        entry.run = None;
        entry.declaration.last = Some(Outcome::Failed(Some(2), Default::default()));
        told(v, &entry, cx);
        assert_eq!(v.footer_mark(Kind::Test), Some(Mark::Failed));

        v.show_terminal(ids[0].0, cx);
        v.terminals.diff.open = true;
        v.choose_beside_view(BesideView::Tasks, cx);
        v.run_declared("terminals".into(), "test".into(), cx);
        assert!(!v.terminals.commands_open);
    });
}
