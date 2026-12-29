
use super::gathered_panel::later;
use super::*;
use std::sync::{Mutex, mpsc};

type Seen = Vec<(bool, Option<Status>, usize)>;

/// A project with a proved run and a `refresh` that answers only when released.
fn with_blocked_refresh(
    script: impl FnOnce(
        Entity<ReviewView>,
        mpsc::Sender<()>,
        Rc<RefCell<Seen>>,
        Arc<AtomicUsize>,
        &mut App,
    ) + 'static,
) -> Seen {
    let seen = Rc::new(RefCell::new(Seen::new()));
    let report = seen.clone();
    gpui_platform::headless().run(move |cx| {
        let (release, gate) = mpsc::channel::<()>();
        let gate = Mutex::new(gate);
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = calls.clone();
        let mut services = services_with(
            Arc::new(|_| Ok(review_with("t"))),
            Arc::new(|_, _| Err("not under test".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        services.refresh = Arc::new(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
            let _ = gate.lock().unwrap().recv_timeout(Duration::from_secs(1));
            Some(vec![grade("a.spec", Vec::new())])
        });
        let root = PathBuf::from("slow-rejudge-workspace");
        let targets = vec![target_at(&root, "src/a.rs")];
        let view = cx.new(|cx| test_view(services, &root, targets, cx));
        view.update(cx, |v, _| {
            v.session.record_run(Verification {
                verdicts: vec![grade("a.spec", Vec::new())],
                summary: RunSummary {
                    finished_at: 60,
                    cache: CacheNote::Miss,
                    error: None,
                },
            });
        });
        script(view.clone(), release, report, calls, cx);
        stop_after(cx, 900, |_| {});
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    seen.take()
}

fn look(view: &Entity<ReviewView>, calls: &AtomicUsize, seen: &RefCell<Seen>, cx: &App) {
    let v = view.read(cx);
    let visible = v.session.visible(v.activity, false);
    seen.borrow_mut().push((
        v.editor.is_some(),
        visible.first().map(|verdict| verdict.status()),
        calls.load(Ordering::SeqCst),
    ));
}

#[test]
fn a_file_is_shown_before_its_verdicts_are_judged_again() {
    let seen = with_blocked_refresh(|view, release, seen, calls, cx| {
        view.update(cx, |v, cx| v.open_target(0, cx));
        later(cx, 150, move |cx| {
            look(&view, &calls, &seen, cx);
            release.send(()).unwrap();
            later(cx, 150, move |cx| {
                look(&view, &calls, &seen, cx);
                // A disk recheck does not wait either.
                view.update(cx, |v, cx| v.recheck_disk(cx));
                later(cx, 150, move |cx| {
                    look(&view, &calls, &seen, cx);
                    release.send(()).unwrap();
                    later(cx, 150, move |cx| look(&view, &calls, &seen, cx));
                });
            });
        });
    });
    assert_eq!(
        seen,
        [
            (true, Some(Status::Stale), 1),
            (true, Some(Status::Proved), 1),
            (true, Some(Status::Stale), 2),
            (true, Some(Status::Proved), 2),
        ]
    );
}

#[test]
fn rejudgements_asked_meanwhile_run_once() {
    let seen = with_blocked_refresh(|view, release, seen, calls, cx| {
        view.update(cx, |v, cx| v.open_target(0, cx));
        later(cx, 100, move |cx| {
            view.update(cx, |v, cx| v.open_target(0, cx));
            later(cx, 100, move |cx| {
                view.update(cx, |v, cx| v.open_target(0, cx));
                later(cx, 100, move |cx| {
                    look(&view, &calls, &seen, cx);
                    // The overtaken answer is dropped: still not current.
                    release.send(()).unwrap();
                    later(cx, 150, move |cx| {
                        look(&view, &calls, &seen, cx);
                        release.send(()).unwrap();
                        later(cx, 150, move |cx| look(&view, &calls, &seen, cx));
                    });
                });
            });
        });
    });
    assert_eq!(
        seen,
        [
            (true, Some(Status::Stale), 1),
            (true, Some(Status::Stale), 2),
            (true, Some(Status::Proved), 2),
        ]
    );
}
