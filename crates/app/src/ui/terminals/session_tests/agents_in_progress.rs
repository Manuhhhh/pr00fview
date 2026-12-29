//! Agents at work: planning and closing them.

use super::*;

#[test]
fn parallel_planning_follows_the_selected_agent_and_service() {
    with_view(|v, cx| {
        let (host, [_, (id, tab)]) = connected(v, cx);
        say(v, &host, tab, Activity::Done, cx);
        assert!(v.planning_target().is_err());
        host.answer([Update::Planning(vec![tab])]);
        v.poll_terminals(cx);
        assert_eq!(v.planning_target(), Ok((tab, true)));
        let other = agent_tab(v, &host, id, Activity::Done, cx);
        assert_eq!(v.planning_target(), Ok((other, false)));
        host.answer([Update::Link(Link::Reconnecting)]);
        v.poll_terminals(cx);
        assert!(v.planning_target().is_err());
    });
}

#[test]
fn closing_a_tab_with_an_agent_in_progress_always_asks() {
    with_view(|v, cx| {
        let (host, [_, (id, first)]) = connected(v, cx);
        v.request_close_terminal(id, cx);
        v.answer_close(CloseAnswer::Cancel, cx);
        v.terminals.close_without_asking = true;

        for activity in [Activity::Working, Activity::AwaitingReply] {
            let tab = agent_tab(v, &host, id, activity, cx);
            v.close_tab(tab, cx);
            assert_eq!(v.terminals.closing, Some(id));
            assert_eq!(
                v.close_answers(),
                [CloseAnswer::Cancel, CloseAnswer::Accept]
            );
            v.answer_close(CloseAnswer::Cancel, cx);
            assert!(tabs_of(v, id).contains(&tab));
            assert_eq!(host.asked(), []);

            v.close_tab(tab, cx);
            v.answer_close(CloseAnswer::Accept, cx);
            assert_eq!(tabs_of(v, id), [first]);
            assert!(host.asked().contains(&Command::Close { tab }));
        }

        // A finished agent closes as before.
        let done = agent_tab(v, &host, id, Activity::Done, cx);
        v.close_tab(done, cx);
        assert_eq!(v.terminals.closing, None);
        assert_eq!(tabs_of(v, id), [first]);
    });
}

#[test]
fn closing_a_workspace_with_an_agent_in_progress_ignores_dont_ask_again() {
    with_view(|v, cx| {
        let (host, [(other, other_tab), (id, tab)]) = connected(v, cx);
        v.terminals.close_without_asking = true;
        say(v, &host, tab, Activity::Working, cx);
        host.asked();

        v.request_close_terminal(id, cx);
        assert_eq!(v.terminals.closing, Some(id));
        v.answer_close(CloseAnswer::Accept, cx);
        assert_eq!(v.terminals.sessions.get(id), None);

        say(v, &host, other_tab, Activity::Done, cx);
        v.request_close_terminal(other, cx);
        assert_eq!(v.terminals.closing, None);
        assert!(v.terminals.sessions.is_empty());
    });
}

#[test]
fn close_others_asks_once_about_every_agent_in_progress() {
    with_view(|v, cx| {
        let (host, [_, (id, keep)]) = connected(v, cx);
        let working = agent_tab(v, &host, id, Activity::Working, cx);
        let waiting = agent_tab(v, &host, id, Activity::AwaitingReply, cx);
        let done = agent_tab(v, &host, id, Activity::Done, cx);

        v.close_others(WindowRef::Tab(keep), cx);
        // What interrupts nothing is gone at once; the rest waits for the answer.
        assert_eq!(tabs_of(v, id), [keep, working, waiting]);
        assert_eq!(v.terminals.closing, Some(id));
        assert!(host.asked().contains(&Command::Close { tab: done }));

        v.answer_close(CloseAnswer::Accept, cx);
        assert_eq!(tabs_of(v, id), [keep]);
        let asked = host.asked();
        assert!(asked.contains(&Command::Close { tab: working }));
        assert!(asked.contains(&Command::Close { tab: waiting }));
    });
}
