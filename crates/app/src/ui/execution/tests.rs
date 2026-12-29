use super::*;
use crate::ui::execution::Freshness;
use pr00fview_core::{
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

/// `Cases` for Vitest, with a second file that lists the same tests.
struct TwoFiles;
impl Provider for TwoFiles {
    fn id(&self) -> &str {
        "vitest"
    }
    fn category(&self) -> Category {
        Category::Tests
    }
    fn detect(&self, inventory: &Inventory) -> Result<Vec<Detection>, ProviderError> {
        Cases("vitest", Category::Tests).detect(inventory)
    }
    fn discover(
        &self,
        detection: &Detection,
        open: &Path,
        files: &dyn FileReader,
    ) -> Result<Discovery, ProviderError> {
        let mut found = Cases("vitest", Category::Tests).discover(detection, open, files)?;
        for mut other in found.declarations.clone() {
            other.identity.path = "other.ts".into();
            other.relation = Relation::Unlinked;
            found.declarations.push(other);
        }
        Ok(found)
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
    unpinned: AtomicBool,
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
            fingerprint: (!self.unpinned.load(Ordering::Relaxed)).then(|| "0".into()),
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
    services.external.runners.insert("runs".into());
    services.providers = Arc::new(vec![Box::new(Cases(provider, category))]);
    let root = Path::new("/execution-workspace");
    let view = cx.new(|cx| test_view(services, root, vec![], cx));
    let file = view.update(cx, |v, cx| {
        let open = Path::new("pkg/counter.ts");
        v.new_draft(root.join(open), cx);
        v.folder_trusted = false;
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
            if cx.update(|cx| ready(view.read(cx))) {
                cx.update(next);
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
    gpui_platform::headless().run(|cx| {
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
    gpui_platform::headless().run(|cx| {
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
    gpui_platform::headless().run(|cx| {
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
fn a_run_with_unobservable_inputs_is_the_last_run_until_something_changes() {
    gpui_platform::headless().run(|cx| {
        let fake = Arc::new(Fake::default());
        fake.unpinned.store(true, Ordering::Relaxed);
        let (view, file) = fixture(cx, fake, "vitest", Category::Tests);
        view.update(cx, |v, cx| {
            assert!(v.execution_badge(&file, cx).is_none());
            v.request_execution(Category::Tests, &file, cx);
            v.confirm_discard(cx);
        });
        until(
            cx,
            view.clone(),
            |v| v.activity == Activity::Idle,
            move |cx| {
                view.update(cx, |v, cx| {
                    let editor = v.editor.as_ref().unwrap().editor.clone();
                    assert!(v.execution_badge(&file, cx).is_some());
                    // Never claimed as current, but not called stale without a reason.
                    assert!(!v.execution_current(&file, cx));
                    assert_eq!(v.execution_freshness(&file, cx), Freshness::LastRun);
                    editor.update(cx, |e, cx| e.type_text("draft", cx));
                    assert_eq!(v.execution_freshness(&file, cx), Freshness::Stale);
                    editor.update(cx, |e, cx| e.discard(cx));
                    assert_eq!(v.execution_freshness(&file, cx), Freshness::LastRun);
                    v.outdate_execution();
                    assert_eq!(v.execution_freshness(&file, cx), Freshness::Stale);
                });
                cx.quit();
            },
        );
    });
}

/// The fixture with the same tests listed in a second file, not open and in a trusted folder.
fn two_files(cx: &mut App, fake: Arc<Fake>) -> (Entity<ReviewView>, [Identity; 2]) {
    let (view, first) = fixture(cx, fake, "vitest", Category::Tests);
    let second = Identity {
        path: "other.ts".into(),
        ..first.clone()
    };
    view.update(cx, |v, _| {
        v.folder_trusted = true;
        let root = Path::new("/execution-workspace");
        let inventory = Inventory { root, files: &[] };
        let open = Path::new("pkg/counter.ts");
        let providers: [Box<dyn Provider>; 1] = [Box::new(TwoFiles)];
        v.gathered = gather(&providers, &Default::default(), &inventory, open, &NoFiles);
    });
    (view, [first, second])
}

#[test]
fn running_all_tests_gives_every_file_its_results() {
    gpui_platform::headless().run(|cx| {
        let fake = Arc::new(Fake::default());
        let (view, files) = two_files(cx, fake.clone());
        view.update(cx, |v, cx| {
            // Asked first where the folder is not trusted; nothing runs meanwhile.
            v.folder_trusted = false;
            v.run_all_tests(cx);
            assert!(matches!(v.discard, Some(Pending::Trust(_))));
            assert!(v.activity == Activity::Idle);
            v.discard = None;
            v.folder_trusted = true;
            v.run_all_tests(cx);
        });
        until(
            cx,
            view.clone(),
            |v| v.activity == Activity::Idle,
            move |cx| {
                let v = view.read(cx);
                assert_eq!(fake.calls.lock().unwrap().len(), 2);
                for file in &files {
                    let outcome = v.execution_outcome(file).expect("a result");
                    assert_eq!(outcome.status, Status::Passed);
                }
                cx.quit();
            },
        );
    });
}

#[test]
fn cancelling_all_tests_leaves_the_files_that_were_waiting_alone() {
    gpui_platform::headless().run(|cx| {
        let fake = Arc::new(Fake::default());
        fake.blocked.store(true, Ordering::Relaxed);
        let (view, files) = two_files(cx, fake.clone());
        view.update(cx, |v, cx| {
            v.run_all_tests(cx);
            v.cancel_execution(None);
        });
        fake.blocked.store(false, Ordering::Relaxed);
        until(
            cx,
            view.clone(),
            |v| v.activity == Activity::Idle,
            move |cx| {
                let v = view.read(cx);
                assert!(fake.calls.lock().unwrap().len() < 2);
                assert!(files.iter().all(|f| v.execution_report(f).is_none()));
                cx.quit();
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
    gpui_platform::headless().run(move |cx| {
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

/// Start at the same TypeScript source as the user. Discovery, the execution
/// adapter and attribution are real. Only the two local executables are doubles.
fn t3_acceptance(category: Category, query: &'static str, path: &'static str) {
    use crate::t2_support::Example;
    use pr00fview_core::domain::panel::Scope;

    let example = Example::new();
    let mut services = example.services(services_with(
        Arc::new(|_| unreachable!()),
        Arc::new(|_, _| unreachable!()),
        Arc::new(|_, _, _| unreachable!()),
        Arc::new(|_, _| unreachable!()),
    ));
    let root = example.root();
    let files = example.files();
    example.install_replay_tools(&mut services);
    gpui_platform::headless().run(move |cx| {
        let view = cx.new(|cx| test_view(services, &root, vec![], cx));
        view.update(cx, |v, cx| {
            v.folder_trusted = false;
            v.nav.files = Arc::new(files);
            v.load_extension_prefs(cx);
            v.open_document(None, root.join("src/counter.ts"), None, cx);
        });
        until(
            cx,
            view.clone(),
            |v| v.tab_count(Category::Tests) == 3 && v.tab_count(Category::Properties) == 1,
            move |cx| {
                let selected = view.update(cx, |v, cx| {
                    v.choose_tab(category, cx);
                    v.choose_scope(Scope::Project, cx);
                    v.panel.set_query(category, query);
                    assert_eq!(v.rows(category).len(), 1);
                    let row = v.rows(category)[0].identity.clone();
                    assert_eq!(row.path, Path::new(path));
                    v.request_execution(category, &row, cx);
                    assert!(v.discard.as_ref().unwrap().body("").contains(path));
                    assert_eq!(v.activity, Activity::Idle);
                    assert_eq!(example.launches(), (0, 0));
                    v.confirm_discard(cx);
                    assert_eq!(v.activity, Activity::Executing);
                    row
                });
                until(
                    cx,
                    view.clone(),
                    |v| v.activity == Activity::Idle,
                    move |cx| {
                        view.update(cx, |v, cx| {
                            assert_eq!(
                                v.editor.as_ref().unwrap().path,
                                root.join("src/counter.ts")
                            );
                            assert_eq!(v.execution_error(&selected), None);
                            v.panel.set_query(category, "");
                            check_replayed_report(v, category, &selected, &example, cx);
                            v.request_execution(category, &selected, cx);
                            assert!(matches!(v.discard, Some(Pending::Run(_))));
                            assert_eq!(v.activity, Activity::Idle);
                        });
                        cx.quit();
                    },
                );
            },
        );
    });
}

fn check_replayed_report(
    v: &ReviewView,
    category: Category,
    selected: &Identity,
    example: &crate::t2_support::Example,
    cx: &App,
) {
    let report = v.execution_report(selected).unwrap();
    assert!(!v.execution_current(selected, cx));
    assert!(report.diagnostics.iter().any(|s| s.contains("not pinned")));
    let rows: Vec<_> = v
        .rows(category)
        .into_iter()
        .filter(|row| row.identity.path == selected.path)
        .map(|row| v.execution_outcome(&row.identity).map(|o| o.status))
        .collect();
    if category == Category::Tests {
        assert_eq!(example.launches(), (1, 0));
        assert_eq!(report.summary, "Vitest passed");
        assert_eq!(
            rows,
            [
                Some(Status::Passed),
                Some(Status::Skipped),
                Some(Status::Pending)
            ]
        );
    } else {
        assert_eq!(example.launches(), (0, 1));
        assert_eq!(report.summary, "TLA-ts invariant violated");
        assert_eq!(rows, [None, None, Some(Status::Counterexample)]);
        let trace = &v.execution_outcome(selected).unwrap().trace;
        assert_eq!(trace.len(), 2);
        assert!(trace[0].ends_with("count = 0"));
        assert!(trace[1].ends_with("count = 1"));
    }
}

#[test]
fn t3_acceptance_vitest_runs_the_entire_filtered_file_after_confirmation() {
    t3_acceptance(Category::Tests, "omitido", "src/counter.test.ts");
}

#[test]
fn t3_acceptance_tla_attributes_only_the_violated_invariant() {
    t3_acceptance(Category::Properties, "tiny", "src/two.tla.ts");
}

#[test]
fn commands_of_a_package_are_offered_once_the_gathered_packages_are_kept() {
    gpui_platform::headless().run(|cx| {
        let (view, _) = fixture(cx, Arc::default(), "vitest", Category::Tests);
        view.update(cx, |v, cx| {
            Arc::get_mut(&mut v.services).unwrap().external.actions = vec![(
                "vitest".into(),
                vec![pr00fview_core::domain::actions::Action {
                    kind: pr00fview_core::domain::actions::ActionKind::Run,
                    label: "Once".into(),
                    command: "bun run {file}".into(),
                    suffixes: vec![".ts".into()],
                    contains: None,
                    in_package: true,
                    project: false,
                }],
            )];
            // As the gathering leaves them: the packages move to the extensions' state.
            v.ext.detections = std::mem::take(&mut v.gathered.detections)
                .into_iter()
                .collect();
            let offered = v.offered(cx);
            let ran: Vec<_> = offered
                .iter()
                .map(|o| (o.folder.as_path(), o.line.as_str()))
                .collect();
            assert_eq!(ran, [(Path::new("pkg"), "bun run 'counter.ts'")]);

            // The workspace comes first, wherever the open file is.
            let actions = &mut Arc::get_mut(&mut v.services).unwrap().external.actions[0].1;
            actions.push(pr00fview_core::domain::actions::Action {
                command: "bun run dev".into(),
                ..actions[0].clone()
            });
            let folders = vec!["other".into(), "pkg".into()];
            v.ext.folders.insert("vitest".into(), folders);
            let offered = v.offered(cx);
            let ran: Vec<_> = offered
                .iter()
                .map(|o| (o.folder.to_str().unwrap(), o.line.as_str()))
                .collect();
            let expected = [
                ("other", "bun run dev"),
                ("pkg", "bun run dev"),
                ("pkg", "bun run 'counter.ts'"),
            ];
            assert_eq!(ran, expected);
        });
        // Quitting from inside `run` leaves the loop waiting: it is asked from a task.
        until(cx, view, |_| true, |cx| cx.quit());
    });
}

#[test]
fn flint_alone_offers_its_commands_even_when_cargo_is_the_compiler() {
    use pr00fview_core::domain::{actions::*, activation::*};
    gpui_platform::headless().run(|cx| {
        let (view, _) = fixture(cx, Arc::default(), "vitest", Category::Tests);
        view.update(cx, |v, cx| {
            let services = Arc::get_mut(&mut v.services).unwrap();
            let run = Action {
                kind: ActionKind::Run,
                label: "Dev".into(),
                command: "{cargo} run".into(),
                suffixes: vec![".ts".into()],
                contains: None,
                in_package: true,
                project: false,
            };
            services.external.actions = ["rust-tests", "flint"]
                .map(|id| (id.into(), vec![run.clone()]))
                .into();
            services.activation = Some(crate::ui::Activations {
                load: Arc::new(|_| unreachable!()),
                set: Arc::new(|_, _, _| unreachable!()),
            });
            for id in ["rust-tests", "flint"] {
                let found = std::mem::take(&mut v.gathered.detections);
                let found = found.into_iter().next().map(|(_, d)| d);
                let found = found.or_else(|| v.ext.detections.values().next().cloned());
                v.ext.detections.insert(id.into(), found.unwrap());
            }
            v.ext.programs.cargo = vec!["pkg".into()];
            // What choosing Cargo stores.
            v.ext.settings.entry("flint".into()).or_default().0 = Mode::Off;
            let lines = |v: &ReviewView, cx: &gpui::App| -> Vec<String> {
                v.offered(cx).into_iter().map(|o| o.line).collect()
            };
            assert!(lines(v, cx).is_empty());
            v.ext.activation.set("flint", Scope::Project);
            assert_eq!(lines(v, cx), ["flint run"]);
            v.ext.activation.set("rust-tests", Scope::Project);
            assert_eq!(lines(v, cx), ["cargo run", "flint run"]);
            // The gathered launcher is typed, without looking at the disk again.
            let local = v.root.as_ref().unwrap().join("flint");
            v.ext.local_flint = Some((local.clone(), true));
            let typed = format!(
                "{} run",
                crate::ui::terminals::quoted(local.to_str().unwrap())
            );
            assert_eq!(lines(v, cx), ["cargo run".to_string(), typed]);
            v.ext.local_flint = None;
            // Before the gather the disk answers.
            let folder =
                std::env::temp_dir().join(format!("pr00fview-flint-{}", std::process::id()));
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("flint"), "").unwrap();
            let root = v.root.replace(folder.clone());
            let before = v.offered(cx).pop().unwrap().line;
            assert!(before.ends_with("flint' run"), "{before}");
            v.root = root;
            std::fs::remove_dir_all(folder).unwrap();
            // Nor is a file needed.
            v.drop_draft(cx);
            assert!(v.editor.is_none());
            assert_eq!(lines(v, cx), ["cargo run", "flint run"]);
        });
        until(cx, view, |_| true, |cx| cx.quit());
    });
}

#[test]
fn an_untrusted_folder_asks_before_verifying_and_a_trusted_one_does_not_ask() {
    gpui_platform::headless().run(|cx| {
        let (view, file) = fixture(cx, Arc::default(), "vitest", Category::Tests);
        view.update(cx, |v, cx| {
            let then = || super::super::trust::Then::Verify;
            assert!(!v.trusted_for(then(), cx));
            assert!(matches!(&v.discard, Some(super::super::Pending::Trust(_))));
            v.discard = None;
            // Refusing an action is not an answer: the next one asks again.
            assert!(!v.trusted_for(then(), cx));
            v.discard = None;
            v.folder_trusted = true;
            assert!(v.trusted_for(then(), cx));
            v.request_execution(Category::Tests, &file, cx);
            assert!(v.discard.is_none());
            assert!(v.activity == Activity::Executing);
        });
        until(cx, view, |v| v.activity == Activity::Idle, |cx| cx.quit());
    });
}

#[test]
fn an_installed_provider_runs_only_while_it_is_allowed_and_says_that_it_can() {
    gpui_platform::headless().run(|cx| {
        for (provider, runs) in [("runs", true), ("only-lists", false)] {
            let (view, file) = fixture(cx, Arc::default(), provider, Category::Tests);
            view.update(cx, |v, _| {
                assert!(!v.execution_allowed(Category::Tests, &file));
                v.ext.allowed.insert(provider.into());
                assert_eq!(v.execution_allowed(Category::Tests, &file), runs);
                assert!(!v.execution_allowed(Category::Properties, &file));
            });
        }
        let (view, _) = fixture(cx, Arc::default(), "runs", Category::Tests);
        until(cx, view, |_| true, |cx| cx.quit());
    });
}

#[test]
fn only_a_run_of_the_tests_counts_as_testing() {
    for (provider, category, testing) in [
        ("tla-ts", Category::Properties, false),
        ("vitest", Category::Tests, true),
    ] {
        gpui_platform::headless().run(move |cx| {
            let fake = Arc::new(Fake::default());
            fake.blocked.store(true, Ordering::Relaxed);
            let (view, file) = fixture(cx, fake.clone(), provider, category);
            view.update(cx, |v, cx| {
                assert!(!v.tests_running());
                v.request_execution(category, &file, cx);
                v.confirm_discard(cx);
                assert!(v.activity == Activity::Executing);
                assert_eq!(v.tests_running(), testing);
            });
            fake.blocked.store(false, Ordering::Relaxed);
            until(
                cx,
                view.clone(),
                |v| v.activity == Activity::Idle,
                move |cx| {
                    assert!(!view.read(cx).tests_running());
                    cx.quit();
                },
            );
        });
    }
}
