//! Opening and closing terminals, and asking first.

use super::*;

#[test]
fn the_panel_shows_a_shell_under_the_code_and_closing_it_ends_nothing() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        v.adopt_terminals(SavedList::default(), Box::new(host.clone()), cx);
        host.answer([Update::Link(Link::Connected)]);
        v.poll_terminals(cx);
        host.asked();

        let id = v.add_terminal(cx);
        v.leave_terminal(cx);
        host.asked();

        // With none chosen, the panel gets a new tab of its own.
        v.choose_dock_tab(cx);
        v.terminals.docked = true;
        v.sync_terminals();
        let tab = v.terminals.dock_tab.unwrap();
        assert_eq!(v.terminals.sessions.get(id).unwrap().tabs.len(), 2);
        assert!(!v.terminals.shown);
        assert!(host.asked().contains(&Command::Show(Some(tab))));

        // Choosing again keeps it, and another tab selected over it changes nothing.
        let first = v.terminals.sessions.get(id).unwrap().tabs[0].id;
        v.terminals.sessions.select_tab(id, first);
        v.choose_dock_tab(cx);
        v.sync_terminals();
        assert_eq!(v.terminals.current_tab().unwrap().id, tab);

        v.terminals.docked = false;
        v.sync_terminals();
        let asked = host.asked();
        assert!(asked.contains(&Command::Show(None)));
        assert!(!asked.iter().any(|c| matches!(c, Command::Close { .. })));
    });
}

#[test]
fn a_new_terminal_launches_one_shell_and_closing_it_asks_first() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        v.adopt_terminals(SavedList::default(), Box::new(host.clone()), cx);
        assert_eq!(host.asked(), []);

        let id = v.add_terminal(cx);
        let tab = v.terminals.sessions.get(id).unwrap().active_tab().id;
        let cwd = v.terminals.sessions.get(id).unwrap().cwd.clone();
        assert_eq!(
            host.asked(),
            [Command::Launch { tab, cwd }, Command::Show(Some(tab))]
        );

        host.answer([
            Update::Link(Link::Connected),
            Update::State(tab, TabState::Live),
        ]);
        v.poll_terminals(cx);
        assert!(v.terminals.writable());

        v.request_close_terminal(id, cx);
        assert_eq!(host.asked(), []);
        v.answer_close(CloseAnswer::Accept, cx);
        assert!(v.terminals.sessions.is_empty());
        assert!(!v.terminals.shown);
        assert_eq!(host.asked(), [Command::Close { tab }, Command::Show(None)]);
    });
}

#[test]
fn while_reconnecting_nothing_is_written_or_ended() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        v.adopt_terminals(SavedList::default(), Box::new(host.clone()), cx);
        let id = v.add_terminal(cx);
        let tab = v.terminals.sessions.get(id).unwrap().active_tab().id;
        host.answer([
            Update::State(tab, TabState::Live),
            Update::Link(Link::Reconnecting),
        ]);
        v.poll_terminals(cx);
        host.asked();

        assert!(!v.terminals.writable());
        // Its process could not be ended, so it is not offered.
        v.request_close_terminal(id, cx);
        assert_eq!(v.terminals.closing, None);
        v.close_tab(tab, cx);
        assert_eq!(v.terminals.sessions.len(), 1);
        assert_eq!(host.asked(), []);
    });
}

#[test]
fn closing_the_only_tab_asks_and_cancel_changes_nothing() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        let (list, [(first_id, first), (second_id, second)]) = stored();
        v.adopt_terminals(list, Box::new(host.clone()), cx);
        host.answer([
            Update::Link(Link::Connected),
            Update::Snapshot(vec![(first, TabState::Live), (second, TabState::Live)]),
        ]);
        v.poll_terminals(cx);
        host.asked();

        v.close_tab(second, cx);
        assert_eq!(v.terminals.closing, Some(second_id));
        v.answer_close(CloseAnswer::Cancel, cx);
        assert_eq!(v.terminals.closing, None);
        assert_eq!(v.terminals.sessions.len(), 2);
        assert_eq!(host.asked(), []);

        v.close_tab(second, cx);
        v.answer_close(CloseAnswer::Accept, cx);
        // The neighbor takes over.
        assert_eq!(v.terminals.sessions.len(), 1);
        assert_eq!(v.terminals.selected, Some(first_id));
        assert!(v.terminals.shown);
        assert_eq!(
            host.asked(),
            [Command::Close { tab: second }, Command::Show(Some(first))]
        );
        // Accepting once does not silence the question.
        v.request_close_terminal(first_id, cx);
        assert_eq!(v.terminals.closing, Some(first_id));
    });
}

#[test]
fn do_not_show_again_is_saved_and_the_next_close_is_immediate() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        let (list, [(first_id, first), (second_id, second)]) = stored();
        v.adopt_terminals(list, Box::new(host.clone()), cx);
        host.answer([
            Update::Link(Link::Connected),
            Update::Snapshot(vec![(first, TabState::Live), (second, TabState::Live)]),
        ]);
        v.poll_terminals(cx);

        v.request_close_terminal(second_id, cx);
        v.answer_close(CloseAnswer::DontAskAgain, cx);
        assert!(v.terminals.saved.close_without_asking);
        assert!(
            host.sent
                .lock()
                .unwrap()
                .iter()
                .any(|c| matches!(c, Command::Save(list) if list.close_without_asking))
        );

        v.close_tab(first, cx);
        assert_eq!(v.terminals.closing, None);
        assert_eq!(v.terminals.sessions.len(), 0);
        assert_eq!(v.terminals.sessions.get(first_id), None);
        // Nothing is left to show.
        assert!(!v.terminals.shown);
    });
}
