//! Chats that come back after the service lost them.

use super::*;

#[test]
fn terminals_the_service_no_longer_holds_are_closed() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        let (list, [(_, first), (second_id, _)]) = stored();
        v.adopt_terminals(list, Box::new(host.clone()), cx);
        host.answer([Update::Snapshot(vec![(first, TabState::Live)])]);

        v.poll_terminals(cx);

        assert_eq!(v.terminals.sessions.len(), 1);
        assert!(v.terminals.sessions.get(second_id).is_none());
        assert!(!v.terminals.shown);
    });
}

fn resumed(tab: u64, session: &str, worker: bool) -> Command {
    Command::Agent(AgentCommand::StartProfile {
        tab,
        cwd: "/w/api".into(),
        agent: Agent::ClaudeCode,
        first: None,
        tuning: Default::default(),
        resume: Some(Resume {
            session: session.into(),
            worker,
        }),
        profile: None,
    })
}

#[test]
fn a_chat_the_service_lost_comes_back_on_its_conversation_and_a_shell_closes() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        let (list, [(first_id, first), (second_id, _)]) = stored_chat();
        v.adopt_terminals(list, Box::new(host.clone()), cx);
        host.asked();
        host.answer([Update::Link(Link::Connected), Update::Snapshot(vec![])]);

        v.poll_terminals(cx);

        assert!(v.terminals.sessions.get(second_id).is_none());
        assert_eq!(
            v.terminals
                .sessions
                .get(first_id)
                .unwrap()
                .active_tab()
                .state,
            TabState::Starting
        );
        let asked = host.asked();
        assert!(asked.contains(&resumed(first, "abc", false)), "{asked:?}");
        // It was on screen, so it is returned to.
        assert!(v.terminals.shown);
    });
}

#[test]
fn a_chat_the_service_still_holds_is_not_started_again() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        let (list, [(_, first), _]) = stored_chat();
        v.adopt_terminals(list, Box::new(host.clone()), cx);
        host.asked();
        host.answer([Update::Snapshot(vec![(first, TabState::Live)])]);

        v.poll_terminals(cx);

        let started = |c: &Command| matches!(c, Command::Agent(AgentCommand::StartProfile { .. }));
        assert!(!host.asked().iter().any(started));
    });
}

#[test]
fn the_conversation_of_a_chat_follows_what_the_service_says() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        let (list, [(_, first), _]) = stored_chat();
        v.adopt_terminals(list, Box::new(host.clone()), cx);

        host.answer([Update::Resumable(first, Some("next".into()))]);
        v.poll_terminals(cx);
        assert_eq!(v.terminals.saved.sessions.conversation(first), Some("next"));

        // Cleared with /new or /clear: the old one does not come back.
        host.answer([Update::Resumable(first, None)]);
        v.poll_terminals(cx);
        assert_eq!(v.terminals.saved.sessions.conversation(first), None);
    });
}

#[test]
fn a_chat_whose_agent_cannot_start_stays_a_chat() {
    with_view(|v, cx| {
        let host = FakeHost::default();
        let (list, [(_, first), _]) = stored_chat();
        v.adopt_terminals(list, Box::new(host.clone()), cx);
        host.asked();
        host.answer([Update::Failed(Fault::AgentNotStarted {
            tab: first,
            why: "claude could not start".into(),
        })]);

        v.poll_terminals(cx);

        assert!(v.terminals.sessions.is_integrated(first));
        assert_eq!(v.terminals.sessions.conversation(first), Some("abc"));
        assert!(v.terminals.problem.is_some());
        assert_eq!(host.asked(), []);
    });
}
