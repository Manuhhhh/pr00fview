use super::*;
use proofview_core::application::standing::CacheNote;
use std::{
    cell::RefCell,
    rc::Rc,
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

#[test]
fn saved_evidence_stays_stale_until_rechecked_even_after_workspace_changes() {
    let summaries = Rc::new(RefCell::new(Vec::new()));
    let observed = summaries.clone();
    let verify_calls = Arc::new(AtomicUsize::new(0));
    let counted = verify_calls.clone();
    Application::headless().run(move |cx| {
        let root = PathBuf::from("editor-test-workspace");
        let other = PathBuf::from("other-test-workspace");
        let cached = Verdict {
            theorem: "a.spec".into(),
            status: Status::Proved,
            detail: String::new(),
            axioms: vec![],
        };
        let run = || RunSummary {
            finished_at: 60,
            cache: CacheNote::Miss,
            error: Some("recorded diagnostic".into()),
        };
        let services = Arc::new(Services {
            discover: Arc::new(|root| {
                Ok(vec![Target {
                    rust: root.join("src/a.rs"),
                    lean: vec![],
                    module: "a".into(),
                }])
            }),
            load: Arc::new(|_| {
                Ok(Review {
                    source: "A".into(),
                    ..empty_review()
                })
            }),
            availability: Arc::new(|_| None),
            verify: Arc::new({
                let cached = cached.clone();
                move |_| {
                    counted.fetch_add(1, Ordering::Relaxed);
                    Verification {
                        verdicts: vec![cached.clone()],
                        summary: run(),
                    }
                }
            }),
            refresh: Arc::new({
                let root = root.clone();
                let cached = cached.clone();
                // The original run matches disk bytes A again after saving B then A.
                move |opened| (opened == root).then(|| vec![cached.clone()])
            }),
            save: Arc::new(|_, _, _, _| Ok(())),
        });
        let view = cx.new(|cx| {
            let mut evidence = Evidence::default();
            evidence.record_run(Verification {
                verdicts: vec![cached],
                summary: run(),
            });
            evidence.invalidate_after_save();
            ReviewView {
                services,
                root: Some(root.clone()),
                targets: vec![],
                current: None,
                notice: None,
                epoch: 0,
                review: empty_review(),
                lines: Vec::new(),
                line_styles: Vec::new(),
                statement_styles: Vec::new(),
                colors: false,
                evidence,
                invalidated_evidence: HashMap::new(),
                states: ReviewStates::default(),
                activity: Activity::Idle,
                review_outdated: false,
                missing: None,
                workspace: 0,
                verdict_epoch: 0,
                analysed: HashMap::new(),
                mono: "monospace",
                selected: 0,
                view: View::Both,
                focus: cx.focus_handle(),
                editor: None,
                editing: false,
                refocus: false,
                code: UniformListScrollHandle::new(),
                contracts: ListState::new(0, ListAlignment::Top, px(300.)),
                function_at: Vec::new(),
            }
        });
        let timeout = cx.background_executor().timer(Duration::from_secs(5));
        cx.spawn(async move |cx| {
            timeout.await;
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
        let first_root = root.clone();
        cx.observe(&view, move |entity, cx| {
            let v = entity.read(cx);
            if v.current.is_none() || v.activity != Activity::Idle {
                return;
            }
            let step = observed.borrow().len();
            let expected = match step {
                0 => (1, &root, 1),
                1 => (2, &other, 2),
                2 => (3, &root, 3),
                3 => (3, &root, 4),
                4 => (4, &root, 5),
                _ => return,
            };
            if (v.workspace, v.root.as_ref(), v.verdict_epoch)
                != (expected.0, Some(expected.1), expected.2)
            {
                return;
            }
            let visible = v.evidence.visible(v.activity, false, v.review_outdated);
            observed.borrow_mut().push((
                visible.first().map(|verdict| verdict.status),
                v.evidence.run.as_ref().and_then(|run| run.error.clone()),
            ));
            match step {
                0 => entity.update(cx, |v, cx| v.open_workspace(other.clone(), cx)),
                1 | 3 => entity.update(cx, |v, cx| v.open_workspace(root.clone(), cx)),
                2 => entity.update(cx, |v, cx| v.start_verify(cx)),
                _ => cx.quit(),
            }
        })
        .detach();
        view.update(cx, |v, cx| v.open_workspace(first_root, cx));
        // Own the view until the app quits, even if the watchdog ends the test.
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    let snapshots = summaries.borrow();
    assert_eq!(snapshots.len(), 5, "workspace sequence did not finish");
    let diagnostic = || Some("recorded diagnostic".to_string());
    assert_eq!(
        snapshots.as_slice(),
        &[
            (Some(Status::Stale), diagnostic()),
            (None, None),
            (Some(Status::Stale), diagnostic()),
            (Some(Status::Proved), diagnostic()),
            (Some(Status::Proved), None),
        ]
    );
    assert_eq!(verify_calls.load(Ordering::Relaxed), 1);
}
