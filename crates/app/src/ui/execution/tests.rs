use super::*;
use proofview_core::{
    application::panel::gather,
    domain::{
        execution::{Outcome, RunReport, RunRequest, Status, attribute_rows},
        panel::{Category, Declaration, Identity, Mode, Relation},
    },
    ports::{
        execution::Execution,
        extension::{Detection, Discovery, Inventory, Provider, ProviderError},
        files::FileReader,
    },
};
use std::sync::Mutex;

struct Cases(&'static str, Category);
impl Provider for Cases {
    fn id(&self) -> &str {
        self.0
    }
    fn category(&self) -> Category {
        self.1
    }
    fn detect(&self, _: &Inventory) -> Result<Vec<Detection>, ProviderError> {
        Ok(vec![Detection {
            root: "pkg".into(),
            reason: "test".into(),
            files: vec![],
        }])
    }
    fn discover(
        &self,
        _: &Detection,
        _: &Path,
        _: &dyn FileReader,
    ) -> Result<Discovery, ProviderError> {
        Ok(Discovery {
            declarations: ["shown", "hidden", "hidden #2"]
                .into_iter()
                .map(|key| Declaration {
                    identity: Identity {
                        provider: self.0.into(),
                        root: "pkg".into(),
                        path: "counter.ts".into(),
                        key: key.into(),
                    },
                    label: key.split(" #").next().unwrap().into(),
                    line: 1,
                    relation: Relation::DeclaredHere,
                    links: vec![],
                })
                .collect(),
            warnings: vec![],
        })
    }
}

struct NoFiles;
impl FileReader for NoFiles {
    fn read(&self, _: &Path) -> io::Result<Vec<u8>> {
        unreachable!()
    }
}

#[derive(Default)]
struct Fake {
    calls: Mutex<Vec<RunRequest>>,
    blocked: AtomicBool,
    saw_cancel: AtomicBool,
    malformed: AtomicBool,
    input: AtomicUsize,
}
impl Execution for Fake {
    fn run(&self, req: &RunRequest, cancel: &AtomicBool) -> Result<RunReport, String> {
        self.calls.lock().unwrap().push(req.clone());
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while self.blocked.load(Ordering::Relaxed) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        self.saw_cancel
            .store(cancel.load(Ordering::Relaxed), Ordering::Relaxed);
        if self.malformed.load(Ordering::Relaxed) {
            return Err("malformed tool output".into());
        }
        let outcome = Outcome {
            status: if req.file.provider == "tla-ts" {
                Status::Counterexample
            } else {
                Status::Passed
            },
            detail: "row evidence".into(),
            trace: if req.file.provider == "tla-ts" {
                vec!["0".into(), "1".into()]
            } else {
                vec![]
            },
        };
        Ok(RunReport {
            summary: "global evidence".into(),
            diagnostics: vec!["diagnostic".into()],
            rows: attribute_rows(
                req,
                vec![
                    ("shown".into(), outcome.clone()),
                    ("hidden".into(), outcome),
                ],
            ),
            fingerprint: Some("0".into()),
        })
    }
    fn fingerprint(&self, _: &RunRequest) -> Result<String, String> {
        match self.input.load(Ordering::Relaxed) {
            2 => Err("unknown tool".into()),
            n => Ok(n.to_string()),
        }
    }
}

fn fixture(
    cx: &mut App,
    fake: Arc<Fake>,
    provider: &'static str,
    category: Category,
) -> (Entity<ReviewView>, Identity) {
    let mut services = services_with(
        Arc::new(|_| Ok(empty_review())),
        Arc::new(|_, _| unreachable!()),
        Arc::new(|_, _, _| unreachable!()),
        Arc::new(|_, _| unreachable!()),
    );
    services.execution = Some(fake);
    services.providers = Arc::new(vec![Box::new(Cases(provider, category))]);
    let root = Path::new("/execution-workspace");
    let view = cx.new(|cx| test_view(services, root, vec![], cx));
    let file = view.update(cx, |v, cx| {
        let open = Path::new("pkg/counter.ts");
        v.new_draft(root.join(open), cx);
        let inventory = Inventory { root, files: &[] };
        v.gathered = gather(
            &v.services.providers,
            &Default::default(),
            &inventory,
            open,
            &NoFiles,
        );
        v.panel.set_query(category, "shown");
        assert_eq!(v.rows(category).len(), 1);
        v.rows(category)[0].identity.clone()
    });
    (view, file)
}

// Wait for a GPUI-owned background completion without blocking the UI thread.
fn until(
    cx: &App,
    view: Entity<ReviewView>,
    ready: impl Fn(&ReviewView) -> bool + 'static,
    next: impl FnOnce(&mut App) + 'static,
) {
    let bg = cx.background_executor().clone();
    cx.spawn(async move |cx| {
        for _ in 0..300 {
            if cx.update(|cx| ready(view.read(cx))).unwrap() {
                cx.update(next).unwrap();
                return;
            }
            bg.timer(Duration::from_millis(10)).await;
        }
        panic!("execution state did not arrive");
    })
    .detach();
}

#[test]
fn extension_execution_requires_confirmation_and_keeps_report_and_rows_separate() {
    Application::headless().run(|cx| {
        let fake = Arc::new(Fake::default());
        let (view, file) = fixture(cx, fake.clone(), "vitest", Category::Tests);
        view.update(cx, |v, cx| {
            assert!(fake.calls.lock().unwrap().is_empty());
            v.request_execution(Category::Tests, &file, cx);
            let confirmation = v.discard.as_ref().unwrap().body("");
            assert!(
                confirmation.contains("Vitest")
                    && confirmation.contains("pkg/counter.ts")
                    && confirmation.contains("/execution-workspace")
            );
            assert!(fake.calls.lock().unwrap().is_empty());
            v.discard = None; // dismiss without trusting
            v.confirm_discard(cx);
            assert!(fake.calls.lock().unwrap().is_empty());
            v.request_execution(Category::Tests, &file, cx);
            v.confirm_discard(cx);
        });
        until(
            cx,
            view.clone(),
            |v| v.activity == Activity::Idle,
            move |cx| {
                let calls = fake.calls.lock().unwrap();
                assert_eq!(calls.len(), 1);
                assert_eq!(
                    calls[0]
                        .rows
                        .iter()
                        .map(|d| d.identity.key.as_str())
                        .collect::<Vec<_>>(),
                    ["shown", "hidden", "hidden #2"]
                );
                let v = view.read(cx);
                let report = v.execution_report(&file).unwrap();
                assert_eq!(
                    (&*report.summary, &report.diagnostics[..]),
                    ("global evidence", &["diagnostic".to_owned()][..])
                );
                assert_eq!(report.rows.len(), 1);
                assert_eq!(report.rows[0].identity, file);
                assert_eq!(v.execution_outcome(&file).unwrap().status, Status::Passed);
                for hidden in &calls[0].rows[1..] {
                    assert!(v.execution_outcome(&hidden.identity).is_none());
                }
                assert!(v.execution_current(&file, cx));
                cx.quit();
            },
        );
    });
}

#[test]
fn extension_execution_retains_original_evidence_when_draft_or_inputs_change() {
    Application::headless().run(|cx| {
        let fake = Arc::new(Fake::default());
        let (view, file) = fixture(cx, fake.clone(), "tla-ts", Category::Properties);
        view.update(cx, |v, cx| {
            v.request_execution(Category::Properties, &file, cx);
            assert!(v.discard.as_ref().unwrap().body("").contains("TLA-ts"));
            v.confirm_discard(cx);
        });
        until(
            cx,
            view.clone(),
            |v| v.activity == Activity::Idle,
            move |cx| {
                view.update(cx, |v, cx| {
                    let editor = v.editor.as_ref().unwrap().editor.clone();
                    assert!(v.execution_current(&file, cx));
                    editor.update(cx, |e, cx| e.type_text("draft", cx));
                    assert!(!v.execution_current(&file, cx));
                    editor.update(cx, |e, cx| e.discard(cx));
                    assert!(v.execution_current(&file, cx));
                    fake.input.store(1, Ordering::Relaxed);
                    v.refresh_execution(cx);
                });
                let id = file.clone();
                until(
                    cx,
                    view.clone(),
                    |v| !v.execution_checking(),
                    move |cx| {
                        view.update(cx, |v, cx| {
                            assert!(!v.execution_current(&id, cx));
                            assert_eq!(v.execution_report(&id).unwrap().summary, "global evidence");
                            fake.input.store(2, Ordering::Relaxed);
                            v.refresh_execution(cx);
                        });
                        until(
                            cx,
                            view.clone(),
                            |v| !v.execution_checking(),
                            move |cx| {
                                let v = view.read(cx);
                                assert!(!v.execution_current(&file, cx));
                                assert_eq!(
                                    v.execution_report(&file).unwrap().rows[0].outcome.trace,
                                    ["0", "1"]
                                );
                                cx.quit();
                            },
                        );
                    },
                );
            },
        );
    });
}

#[test]
fn extension_execution_malformed_output_and_unknown_inputs_never_claim_current_evidence() {
    Application::headless().run(|cx| {
        let fake = Arc::new(Fake::default());
        fake.malformed.store(true, Ordering::Relaxed);
        fake.input.store(2, Ordering::Relaxed);
        let (view, file) = fixture(cx, fake.clone(), "vitest", Category::Tests);
        view.update(cx, |v, cx| {
            v.request_execution(Category::Tests, &file, cx);
            v.confirm_discard(cx);
        });
        until(
            cx,
            view.clone(),
            |v| v.activity == Activity::Idle,
            move |cx| {
                view.update(cx, |v, cx| {
                    assert_eq!(v.execution_error(&file), Some("malformed tool output"));
                    assert!(v.execution_report(&file).is_none());
                    assert!(v.execution_outcome(&file).is_none());
                    fake.malformed.store(false, Ordering::Relaxed);
                    v.request_execution(Category::Tests, &file, cx);
                    v.confirm_discard(cx);
                });
                until(
                    cx,
                    view.clone(),
                    |v| v.activity == Activity::Idle,
                    move |cx| {
                        let v = view.read(cx);
                        assert_eq!(v.execution_error(&file), None);
                        assert!(v.execution_report(&file).is_some());
                        assert!(!v.execution_current(&file, cx));
                        cx.quit();
                    },
                );
            },
        );
    });
}

#[test]
fn extension_execution_off_then_on_discards_the_late_report() {
    late_run(|view, fake, cx| {
        view.update(cx, |v, cx| {
            v.set_extension_mode("vitest", Mode::Off, cx);
            v.set_extension_mode("vitest", Mode::Auto, cx);
        });
        release_late_run(&view, &fake, cx);
    });
}

#[test]
fn extension_execution_switch_away_and_back_discards_the_late_report() {
    late_run(|view, fake, cx| {
        let original = view.read(cx).root.clone().unwrap();
        let other = PathBuf::from("/other-execution-workspace");
        view.update(cx, |v, cx| v.open_workspace(other.clone(), cx));
        until(
            cx,
            view.clone(),
            move |v| v.root.as_ref() == Some(&other),
            move |cx| {
                view.update(cx, |v, cx| v.open_workspace(original.clone(), cx));
                until(
                    cx,
                    view.clone(),
                    move |v| v.root.as_ref() == Some(&original),
                    move |cx| {
                        release_late_run(&view, &fake, cx);
                    },
                );
            },
        );
    });
}

#[test]
fn extension_execution_explicit_cancel_keeps_exclusion_until_the_worker_returns() {
    late_run(|view, fake, cx| {
        view.update(cx, |v, _| v.cancel_execution(None));
        release_late_run(&view, &fake, cx);
    });
}

fn release_late_run(view: &Entity<ReviewView>, fake: &Fake, cx: &mut App) {
    view.update(cx, |v, cx| {
        v.save(cx);
        v.start_verify(cx);
        assert_eq!(v.activity, Activity::Executing);
        fake.blocked.store(false, Ordering::Relaxed);
    });
}

fn late_run(cancel: fn(Entity<ReviewView>, Arc<Fake>, &mut App)) {
    Application::headless().run(move |cx| {
        let fake = Arc::new(Fake::default());
        fake.blocked.store(true, Ordering::Relaxed);
        let (view, file) = fixture(cx, fake.clone(), "vitest", Category::Tests);
        view.update(cx, |v, cx| {
            v.request_execution(Category::Tests, &file, cx);
            v.confirm_discard(cx);
        });
        let running = fake.clone();
        until(
            cx,
            view.clone(),
            move |_| !running.calls.lock().unwrap().is_empty(),
            move |cx| {
                cancel(view.clone(), fake.clone(), cx);
                until(
                    cx,
                    view.clone(),
                    |v| v.activity == Activity::Idle,
                    move |cx| {
                        assert!(fake.saw_cancel.load(Ordering::Relaxed));
                        assert!(view.read(cx).execution_report(&file).is_none());
                        assert_eq!(fake.calls.lock().unwrap().len(), 1);
                        cx.quit();
                    },
                );
            },
        );
    });
}
