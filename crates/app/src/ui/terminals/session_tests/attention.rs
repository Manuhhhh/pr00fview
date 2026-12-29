//! What marks or sounds when an agent needs the user.

use super::*;

#[test]
fn a_background_agent_is_marked_without_moving_anything_or_answering() {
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
        let saved = v.terminals.saved.clone();

        let presence = Presence {
            agent: Agent::Codex,
            activity: Some(Activity::AwaitingReply),
        };
        host.answer([Update::Agent(first, Some(presence))]);
        v.poll_terminals(cx);

        let session = v.terminals.sessions.get(first_id).unwrap();
        assert_eq!(session.name, "api");
        assert_eq!(v.terminals.session_agent(session), Some(presence));
        assert_eq!(v.terminals.selected, Some(second_id));
        // Nothing is typed, shown or stored because of it.
        assert_eq!(host.asked(), []);
        assert_eq!(v.terminals.saved, saved);

        // Another tab of the session with less to say does not hide it.
        let other = v.terminals.sessions.open_tab(first_id).unwrap();
        let idle = Presence {
            agent: Agent::Pi,
            activity: None,
        };
        host.answer([Update::Agent(other, Some(idle))]);
        v.poll_terminals(cx);
        let session = v.terminals.sessions.get(first_id).unwrap();
        assert_eq!(v.terminals.session_agent(session), Some(presence));

        // An ended shell or a lost service leaves nothing that looks current.
        host.answer([Update::State(first, TabState::Ended(None))]);
        v.poll_terminals(cx);
        let session = v.terminals.sessions.get(first_id).unwrap();
        assert_eq!(v.terminals.session_agent(session), Some(idle));
        host.answer([Update::Link(Link::Reconnecting)]);
        v.poll_terminals(cx);
        let session = v.terminals.sessions.get(first_id).unwrap();
        assert_eq!(v.terminals.session_agent(session), None);
    });
}
