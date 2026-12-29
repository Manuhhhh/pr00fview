//! Reopening the list and choosing where to start.

use super::*;

#[test]
fn reopening_shows_the_list_at_once_and_returns_to_a_live_terminal_without_launching() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        let (list, [(_, first), (second_id, second)]) = stored();

        v.adopt_terminals(list, Box::new(host.clone()), cx);
        assert_eq!(v.terminals.sessions.len(), 2);
        assert!(!v.terminals.shown);
        assert_eq!(host.asked(), [Command::Connect]);

        host.answer([
            Update::Link(Link::Connected),
            Update::Snapshot(vec![(second, TabState::Live)]),
        ]);
        v.poll_terminals(cx);

        assert!(v.terminals.shown);
        assert_eq!(v.terminals.selected, Some(second_id));
        assert_eq!(host.asked(), [Command::Show(Some(second))]);
        // The terminal whose process the service no longer has is closed; nothing runs again.
        assert!(v.terminals.sessions.tab(first).is_none());
        assert_eq!(v.terminals.sessions.len(), 1);
    });
}

#[test]
fn a_new_session_opens_the_default_agent_first() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        v.adopt_terminals(SavedList::default(), Box::new(host.clone()), cx);
        let pasted = |host: &FakeHost| -> Vec<String> {
            let asked = host.asked().into_iter();
            asked
                .filter_map(|c| match c {
                    Command::Paste(line) => Some(line),
                    _ => None,
                })
                .collect()
        };
        let load = |agent: &'static str, ai: &'static str| {
            crate::ui::load_preferences(move |name| match name {
                "default-agent" => Ok(agent.into()),
                "ai" => Ok(ai.into()),
                _ => Err(io::ErrorKind::NotFound.into()),
            });
        };
        // Nothing chosen: only the shell, as before.
        v.add_terminal(cx);
        assert_eq!(pasted(&host), [""; 0]);

        load("codex", "");
        let id = v.add_terminal(cx);
        assert_eq!(pasted(&host), ["codex"]);
        // Another tab of the session is a plain shell.
        v.terminals.sessions.open_tab(id);
        assert_eq!(pasted(&host), [""; 0]);

        load("codex", "agents=off");
        v.add_terminal(cx);
        assert_eq!(pasted(&host), [""; 0]);
    });
}

#[test]
fn the_closed_side_bar_lists_each_terminal_workspace_with_what_waits_on_the_user() {
    with_view(|v, cx| {
        let (list, [(first_id, first), (second_id, _)]) = stored();
        let host = FakeHost::default();
        v.adopt_terminals(list, Box::new(host.clone()), cx);
        let presence = Presence {
            agent: Agent::Codex,
            activity: Some(Activity::AwaitingReply),
        };
        host.answer([Update::Agent(first, Some(presence))]);
        v.poll_terminals(cx);
        v.terminals.selected = Some(second_id);

        let marks = v.terminal_marks();

        let shown: Vec<_> = marks
            .iter()
            .map(|m| (m.id, m.initial.as_str(), m.selected, m.attention))
            .collect();
        let amber = crate::ui::theme::ink::amber();
        assert_eq!(
            shown,
            [
                (first_id, "A", false, Some(amber)),
                (second_id, "W", true, None)
            ]
        );
    });
}

#[test]
fn a_terminal_that_no_longer_runs_is_not_returned_to() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        let (list, _) = stored();
        v.adopt_terminals(list, Box::new(host.clone()), cx);
        host.answer([Update::Snapshot(vec![])]);

        v.poll_terminals(cx);

        assert!(!v.terminals.shown);
        assert_eq!(host.asked(), [Command::Connect]);
    });
}
