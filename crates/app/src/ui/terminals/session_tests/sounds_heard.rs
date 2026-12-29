//! The sounds an agent plays.

use super::*;

#[test]
fn an_agent_that_asks_or_finishes_plays_the_chosen_sound() {
    let sounds = Arc::new(FakeSounds::default());
    let player = sounds.clone();
    gpui_platform::headless().run(move |cx| {
        crate::ui::sounds::set_stored("finished=/s/done.oga\nquestion=/s/ask.oga");
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        services.sounds = player;
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        view.update(cx, |v, cx| {
            let host = FakeHost::default();
            let (list, [(_, first), (_, second)]) = stored();
            v.adopt_terminals(list, Box::new(host.clone()), cx);
            let presence = |activity| {
                Some(Presence {
                    agent: Agent::ClaudeCode,
                    activity: Some(activity),
                })
            };
            host.answer([
                Update::Link(Link::Connected),
                Update::Snapshot(vec![(first, TabState::Live), (second, TabState::Live)]),
                // Already done when the window connected: silent.
                Update::Agent(second, presence(Activity::Done)),
                Update::Agent(first, presence(Activity::Working)),
                Update::Agent(first, presence(Activity::AwaitingReply)),
                Update::Agent(first, presence(Activity::Working)),
                Update::Agent(first, presence(Activity::Done)),
            ]);
            v.poll_terminals(cx);
        });
        stop_after(cx, 50, |_| {});
    });
    crate::ui::sounds::set_stored("");
    let mut played = sounds.0.lock().unwrap().clone();
    played.sort();
    assert_eq!(
        played,
        ["/s/ask.oga", "/s/done.oga"].map(std::path::PathBuf::from)
    );
}

#[test]
fn the_sounds_can_be_off_or_heard_even_from_the_terminal_on_screen() {
    for (when, heard) in [("never", 0), ("unseen", 1), ("always", 2)] {
        let sounds = Arc::new(FakeSounds::default());
        let player = sounds.clone();
        gpui_platform::headless().run(move |cx| {
            crate::ui::sounds::set_stored(&format!("when={when}\nquestion=/s/ask.oga"));
            let mut services = services_with(
                Arc::new(|_| Err(io::Error::other("not under test"))),
                no_statements().check,
                no_statements().accept,
                no_statements().undo,
            );
            services.sounds = player;
            let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
            view.update(cx, |v, cx| {
                let host = FakeHost::default();
                let (list, [(_, hidden), (_, seen)]) = stored();
                v.adopt_terminals(list, Box::new(host.clone()), cx);
                v.terminals.window_active = true;
                let asks = Some(Presence {
                    agent: Agent::ClaudeCode,
                    activity: Some(Activity::AwaitingReply),
                });
                host.answer([
                    Update::Link(Link::Connected),
                    Update::Snapshot(vec![(hidden, TabState::Live), (seen, TabState::Live)]),
                    Update::Agent(seen, asks),
                    Update::Agent(hidden, asks),
                ]);
                v.poll_terminals(cx);
            });
            stop_after(cx, 50, |_| {});
        });
        crate::ui::sounds::set_stored("");
        assert_eq!(sounds.0.lock().unwrap().len(), heard, "{when}");
    }
}

#[test]
fn only_the_terminal_on_screen_in_an_active_window_is_silent() {
    let sounds = Arc::new(FakeSounds::default());
    let player = sounds.clone();
    gpui_platform::headless().run(move |cx| {
        crate::ui::sounds::set_stored("finished=/s/done.oga\nquestion=/s/ask.oga");
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        services.sounds = player;
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        view.update(cx, |v, cx| {
            let host = FakeHost::default();
            let (list, [(_, hidden), (_, seen)]) = stored();
            v.adopt_terminals(list, Box::new(host.clone()), cx);
            host.answer([
                Update::Link(Link::Connected),
                Update::Snapshot(vec![(hidden, TabState::Live), (seen, TabState::Live)]),
            ]);
            v.poll_terminals(cx);
            let mut report = |v: &mut ReviewView, tab, activity| {
                host.answer([Update::Agent(
                    tab,
                    Some(Presence {
                        agent: Agent::ClaudeCode,
                        activity: Some(activity),
                    }),
                )]);
                v.poll_terminals(cx);
            };
            v.terminals.window_active = true;
            // On screen and focused: silent.
            report(v, seen, Activity::AwaitingReply);
            // Another terminal is not being looked at.
            report(v, hidden, Activity::AwaitingReply);
            // Nor is this one while something else covers the terminals.
            v.terminals.shown = false;
            report(v, seen, Activity::Done);
            // Nor with the window in the background.
            v.terminals.shown = true;
            v.terminals.window_active = false;
            report(v, seen, Activity::AwaitingReply);
        });
        stop_after(cx, 50, |_| {});
    });
    crate::ui::sounds::set_stored("");
    let mut played = sounds.0.lock().unwrap().clone();
    played.sort();
    assert_eq!(
        played,
        ["/s/ask.oga", "/s/ask.oga", "/s/done.oga"].map(std::path::PathBuf::from)
    );
}
