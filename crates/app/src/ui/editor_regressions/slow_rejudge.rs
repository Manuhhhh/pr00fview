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
            let _ = gate.lock().unwrap().recv_timeout(Duration::from_secs(10));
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
        stop_after(cx, 30_000, |_| {});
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

/// Runs `step` once the file is open and `ready` holds.
fn once(
    cx: &mut App,
    view: &Entity<ReviewView>,
    what: &'static str,
    ready: impl Fn(&ReviewView) -> bool + 'static,
    step: impl FnOnce(&mut App) + 'static,
) {
    let view = view.clone();
    let holds = move |cx: &mut App| {
        let v = view.read(cx);
        opened(v) && ready(v)
    };
    when(cx, what, holds, step);
}

fn judged(v: &ReviewView) -> bool {
    !v.session.rejudging()
}

#[test]
fn a_file_is_shown_before_its_verdicts_are_judged_again() {
    let seen = with_blocked_refresh(|view, release, seen, calls, cx| {
        view.update(cx, |v, cx| v.open_target(0, cx));
        let asked = calls.clone();
        let first = move |_: &ReviewView| asked.load(Ordering::SeqCst) == 1;
        once(cx, &view.clone(), "it is judged again", first, move |cx| {
            look(&view, &calls, &seen, cx);
            release.send(()).unwrap();
            once(
                cx,
                &view.clone(),
                "the verdict is current",
                judged,
                move |cx| {
                    look(&view, &calls, &seen, cx);
                    // A disk recheck does not wait either.
                    view.update(cx, |v, cx| v.recheck_disk(cx));
                    let asked = calls.clone();
                    let again = move |_: &ReviewView| asked.load(Ordering::SeqCst) == 2;
                    once(cx, &view.clone(), "the recheck judges", again, move |cx| {
                        look(&view, &calls, &seen, cx);
                        release.send(()).unwrap();
                        once(
                            cx,
                            &view.clone(),
                            "it is current again",
                            judged,
                            move |cx| {
                                look(&view, &calls, &seen, cx);
                                cx.quit();
                            },
                        );
                    });
                },
            );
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
        once(
            cx,
            &view.clone(),
            "the first open ends",
            |_| true,
            move |cx| {
                view.update(cx, |v, cx| v.open_target(0, cx));
                once(
                    cx,
                    &view.clone(),
                    "the second open ends",
                    |_| true,
                    move |cx| {
                        view.update(cx, |v, cx| v.open_target(0, cx));
                        let asked = calls.clone();
                        let asked = move |_: &ReviewView| asked.load(Ordering::SeqCst) == 1;
                        once(cx, &view.clone(), "the third open ends", asked, move |cx| {
                            look(&view, &calls, &seen, cx);
                            // The overtaken answer is dropped: still not current.
                            release.send(()).unwrap();
                            let count = calls.clone();
                            let next = move |_: &ReviewView| count.load(Ordering::SeqCst) == 2;
                            once(
                                cx,
                                &view.clone(),
                                "the one asked meanwhile runs",
                                next,
                                move |cx| {
                                    look(&view, &calls, &seen, cx);
                                    release.send(()).unwrap();
                                    once(cx, &view.clone(), "it is current", judged, move |cx| {
                                        look(&view, &calls, &seen, cx);
                                        cx.quit();
                                    });
                                },
                            );
                        });
                    },
                );
            },
        );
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
