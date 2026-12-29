//! Switches that block or allow what agents do.

use super::*;

#[test]
fn blocking_holds_whatever_another_window_chose_and_drops_what_waits() {
    let done = std::rc::Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    gpui_platform::headless().run(move |cx| {
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        services.ai_choices = choices_on_disk;
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        let host = view.update(cx, blocking_script);
        cx.spawn(async move |cx| {
            let sent = |command| host.sent.lock().unwrap().contains(&command);
            until(cx, "the blocked job is stopped", |_| {
                sent(Command::Commands(CommandAction::Stop(2)))
            })
            .await;
            cx.update(|cx| view.update(cx, |v, cx| blocked_then_allowed(v, &host, cx)));
            until(cx, "commands are stored as allowed again", |_| {
                let stored = choices_on_disk(&[]).unwrap();
                pr00fview_core::domain::agent::AiFeature::Commands.enabled(&stored)
            })
            .await;
            cx.update(|cx| view.update(cx, |v, cx| switched_off_yolo(v, &host, cx)));
            until(cx, "yolo is ended", |_| {
                sent(Command::Commands(CommandAction::Yolo(false)))
            })
            .await;
            cx.update(|cx| {
                switched_off_in_settings(&host);
                finished.set(true);
                cx.quit();
            });
        })
        .detach();
        stop_after(cx, 30_000, |_| {});
    });
    assert!(done.get(), "the script did not finish");
}

fn blocking_script(v: &mut ReviewView, cx: &mut Context<ReviewView>) -> FakeHost {
    use crate::ui::commands::Level;
    let (host, _) = connected(v, cx);
    let entry = |id, running| CommandEntry {
        declaration: Declaration {
            allow_args: false,
            args: Vec::new(),
            id,
            folder: "terminals".into(),
            label: format!("job{id}"),
            command: "make".into(),
            overrides: false,
            kind: Kind::Custom,
            approved: true,
            longest: None,
            last: None,
        },
        run: Some(Progress {
            running,
            elapsed: Default::default(),
            overdue: false,
            cpu: None,
        }),
        log: None,
        tabs: None,
    };
    v.terminals.commands = vec![entry(1, true), entry(2, false)];
    // This window last read them off; another one has allowed them since.
    crate::ui::ai::set_stored("commands=off");
    v.choose_level(Level::Blocked, cx);
    host
}

fn blocked_then_allowed(v: &mut ReviewView, host: &FakeHost, cx: &mut Context<ReviewView>) {
    use crate::ui::commands::Level;
    use pr00fview_core::domain::agent::AiFeature;
    let stored = choices_on_disk(&[]).unwrap();
    assert!(!AiFeature::Commands.enabled(&stored), "{stored}");
    let stop = |id| Command::Commands(CommandAction::Stop(id));
    assert_eq!(host.asked(), [stop(2)]);

    // Switching them off in Settings ends yolo, which would resume by itself.
    v.choose_level(Level::Ask, cx);
}

fn switched_off_yolo(v: &mut ReviewView, host: &FakeHost, cx: &mut Context<ReviewView>) {
    use pr00fview_core::domain::agent::AiFeature;
    v.terminals.commands.clear();
    v.terminals.yolo = true;
    host.asked();
    v.toggle_feature(AiFeature::Commands, cx);
}

fn switched_off_in_settings(host: &FakeHost) {
    assert_eq!(
        host.asked(),
        [Command::Commands(CommandAction::Yolo(false))]
    );
}
