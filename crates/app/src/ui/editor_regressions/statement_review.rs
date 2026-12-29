//! Accepting, revoking and filtering theorem statements.

use super::*;

#[test]
fn a_slow_statement_answer_never_replaces_a_newer_file() {
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("statements-stale-workspace");
        let targets = vec![
            target_at(&root, "src/slow.rs"),
            target_at(&root, "src/fast.rs"),
        ];
        let (release, held) = std::sync::mpsc::channel();
        let held = std::sync::Mutex::new(held);
        let services = services_with(
            Arc::new(|_| Ok(review_with("t"))),
            Arc::new(move |_, target| {
                if target.module == "src/slow.rs" {
                    held.lock()
                        .unwrap()
                        .recv_timeout(Duration::from_secs(10))
                        .expect("the newer answer was shown");
                    Ok(statement_check("slow", StatementState::Changed))
                } else {
                    Ok(statement_check("fast", StatementState::Unchanged))
                }
            }),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        let view = cx.new(|cx| test_view(services, &root, targets, cx));
        let mut switched = false;
        cx.observe(&view, move |entity, cx| {
            if !switched && entity.read(cx).current == Some(0) {
                switched = true;
                entity.update(cx, |v, cx| v.open_target(1, cx));
            }
            // The slow answer is let out only once the newer one is on screen.
            let shown = matches!(&entity.read(cx).statements,
                StatementsView::Ready(ready) if ready.check.names == ["fast"]);
            if shown {
                let _ = release.send(());
            }
        })
        .detach();
        let finished = view.clone();
        stop_after(cx, 1500, move |cx| {
            let v = finished.read(cx);
            let names = match &v.statements {
                StatementsView::Ready(ready) => Some(ready.check.names.clone()),
                _ => None,
            };
            *report.borrow_mut() = Some((v.current, names));
        });
        view.update(cx, |v, cx| v.open_target(0, cx));
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    assert_eq!(
        *seen.borrow(),
        Some((Some(1), Some(vec!["fast".to_string()]))),
        "the answer for the file left behind must be dropped"
    );
}

#[test]
fn accepting_writes_the_shown_snapshot_rechecks_and_leaves_review_states_alone() {
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    let accepted = Arc::new(AtomicBool::new(false));
    let written = Arc::new(std::sync::Mutex::new(Vec::new()));
    let writes = written.clone();
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("statements-accept-workspace");
        let flag = accepted.clone();
        let services = services_with(
            Arc::new(|_| Ok(review_with("t"))),
            Arc::new(move |_, _| {
                let state = if flag.load(Ordering::SeqCst) {
                    StatementState::Unchanged
                } else {
                    StatementState::New
                };
                Ok(statement_check("t", state))
            }),
            Arc::new(move |_, _, check| {
                writes.lock().unwrap().push(check.clone());
                accepted.store(true, Ordering::SeqCst);
                Ok(())
            }),
            Arc::new(|_, _| Err("not under test".into())),
        );
        let targets = vec![target_at(&root, "src/a.rs")];
        let view = cx.new(|cx| test_view(services, &root, targets, cx));
        let mut before = None;
        let record = report.clone();
        cx.observe(&view, move |entity, cx| {
            let v = entity.read(cx);
            let states = review_states(&v.review, &[]);
            match v.statements.state_of("t") {
                Some(StatementState::New) if before.is_none() => {
                    before = Some(states);
                    entity.update(cx, |v, cx| v.start_accept(cx));
                }
                Some(StatementState::Unchanged) if before.is_some() => {
                    *record.borrow_mut() = Some((before.take() == Some(states), v.notice.clone()));
                    cx.quit();
                }
                _ => {}
            }
        })
        .detach();
        stop_after(cx, 5000, |_| {});
        view.update(cx, |v, cx| v.open_target(0, cx));
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    assert_eq!(
        *seen.borrow(),
        Some((true, Some("Aceptado 1 enunciado".to_string())))
    );
    assert_eq!(
        *written.lock().unwrap(),
        vec![statement_check("t", StatementState::New)],
        "accept stores exactly the check that was shown"
    );
}

#[test]
fn undoing_returns_to_the_pre_accept_states_rechecks_and_leaves_review_states_alone() {
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    let accepted = Arc::new(AtomicBool::new(false));
    let undone = Arc::new(AtomicUsize::new(0));
    let undo_calls = undone.clone();
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("statements-undo-workspace");
        let (on_check, on_accept, on_undo) = (accepted.clone(), accepted.clone(), accepted);
        let services = services_with(
            Arc::new(|_| Ok(review_with("t"))),
            Arc::new(move |_, _| {
                let mut check = statement_check("t", StatementState::New);
                if on_check.load(Ordering::SeqCst) {
                    check = statement_check("t", StatementState::Unchanged);
                    check.can_undo = true;
                }
                Ok(check)
            }),
            Arc::new(move |_, _, _| {
                on_accept.store(true, Ordering::SeqCst);
                Ok(())
            }),
            Arc::new(move |_, _| {
                undo_calls.fetch_add(1, Ordering::SeqCst);
                on_undo.store(false, Ordering::SeqCst);
                Ok(())
            }),
        );
        let targets = vec![target_at(&root, "src/a.rs")];
        let view = cx.new(|cx| test_view(services, &root, targets, cx));
        let (mut before, mut accepting, mut undoing) = (None, false, false);
        let record = report.clone();
        cx.observe(&view, move |entity, cx| {
            let v = entity.read(cx);
            let states = review_states(&v.review, &[]);
            match v.statements.state_of("t") {
                Some(StatementState::New) if before.is_none() => {
                    before = Some(states);
                    entity.update(cx, |v, cx| v.start_accept(cx));
                }
                Some(StatementState::Unchanged) if before.is_some() && !accepting => {
                    accepting = true;
                    entity.update(cx, |v, cx| v.start_undo(cx));
                }
                Some(StatementState::New) if accepting && !undoing => {
                    undoing = true;
                    *record.borrow_mut() = Some((before.take() == Some(states), v.notice.clone()));
                    cx.quit();
                }
                _ => {}
            }
        })
        .detach();
        stop_after(cx, 5000, |_| {});
        view.update(cx, |v, cx| v.open_target(0, cx));
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    assert_eq!(
        *seen.borrow(),
        Some((true, Some("Aceptación deshecha".to_string())))
    );
    assert_eq!(undone.load(Ordering::SeqCst), 1);
}

#[test]
fn saved_evidence_stays_stale_until_rechecked_even_after_workspace_changes() {
    let summaries = Rc::new(RefCell::new(Vec::new()));
    let observed = summaries.clone();
    let verify_calls = Arc::new(AtomicUsize::new(0));
    let counted = verify_calls.clone();
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("editor-test-workspace");
        let other = PathBuf::from("other-test-workspace");
        let cached = grade("a.spec", Vec::new());
        let run = || RunSummary {
            finished_at: 60,
            cache: CacheNote::Miss,
            error: Some("recorded diagnostic".into()),
        };
        let load_a: Load = Arc::new(|_| {
            Ok(Review {
                source: "A".into(),
                ..empty_review()
            })
        });
        let mut services = Arc::new(Services {
            external: Default::default(),
            extensions: None,
            execution: None,
            providers: Arc::default(),
            load_prefs: Arc::new(|_| Default::default()),
            activation: None,
            updates: None,
            save_prefs: Arc::new(|_, _, _, _| Ok(())),
            tool_status: Arc::new(|_, _| None),
            read_text: Arc::new(|_, _| Err(io::ErrorKind::NotFound.into())),
            declarations: |_| Default::default(),
            functions: |_| vec![],
            explain: |_| None,
            markdown: |_| vec![],
            past_sessions: |_| vec![],
            save_attachment: |_, _| Err(std::io::ErrorKind::Unsupported.into()),
            save_language: |_| Ok(()),
            save_preference: |_, _| Ok(()),
            worker_instructions: || Ok(None),
            orchestrator_instructions: || Ok(None),
            save_prompt: |_| Err(io::ErrorKind::Unsupported.into()),
            tasks: |_| Ok(Default::default()),
            ai_choices: |_| Ok(String::new()),
            installed: |_| false,
            profiles: || Ok(Vec::new()),
            profiles_file: || Err(std::io::ErrorKind::Unsupported.into()),
            default_profile: || Err(std::io::ErrorKind::Unsupported.into()),
            edit_profiles: |_| Ok(Default::default()),
            agent_models: |_| Ok(Vec::new()),
            media: Arc::new(FakeMedia::default()),
            pictures: Arc::new(NoPictures),
            sounds: Arc::new(NoSounds),
            recent: Arc::new(workspace_selector::FakeRecent::default()),
            drafts: Arc::new(FakeDrafts::default()),
            notes: Arc::new(FakeNotes::default()),
            navigation: Arc::new(MemoryProject::default()),
            git: Arc::new(NoGit),
            git_write: Arc::new(NoGit),
            worktrees: Arc::new(NoGit),
            pulls: Arc::new(NoGit),
            explorer: Arc::new(FakeExplorer),
            discover: Arc::new(|root| {
                Ok(vec![Target {
                    rust: root.join("src/a.rs"),
                    lean: vec![],
                    module: "a".into(),
                }])
            }),
            load: load_a.clone(),
            load_first: load_a,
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
            read_disk: Arc::new(|_| Err(io::ErrorKind::NotFound.into())),
            save: Arc::new(|_, _, _, _| Ok(())),
            highlight: Arc::new(|_, _| Vec::new()),
            statements: no_statements(),
        });
        Arc::get_mut(&mut services).unwrap().external.trust = Arc::new(|_| Some(true));
        let view = cx.new(|cx| {
            let mut evidence = Evidence::default();
            evidence.record_run(Verification {
                verdicts: vec![cached],
                summary: run(),
            });
            evidence.invalidate_after_save();
            ReviewView {
                chat: super::chat::Chat::new(cx),
                update: Default::default(),
                panel: Default::default(),
                gathered: Default::default(),
                ext: Default::default(),
                lint: Default::default(),
                lsp: Default::default(),
                editing: Default::default(),
                new_terminal: Default::default(),
                execution: Default::default(),
                nav: Navigator::new(cx),
                terminals: terminals::Terminals::new(cx),
                task_popups: Default::default(),
                notes: notes::Notes::new(cx),
                worktrees: Default::default(),
                find: find::Find::new(cx),
                menus: Default::default(),
                selector: Default::default(),
                saving_language: false,
                unsaved: Default::default(),
                persisting: false,
                readings: Vec::new(),
                layout: Layout::default(),
                side: Default::default(),
                services,
                root: Some(root.clone()),
                targets: vec![],
                current: None,
                notice: None,
                session: ReviewSession::with_evidence(evidence),
                review: empty_review(),
                lines: Vec::new(),
                line_styles: Vec::new(),
                statement_styles: Vec::new(),
                colors: false,
                env_shown: false,
                surfaces: Default::default(),
                markdown: Default::default(),
                media: Default::default(),
                states: ReviewStates::default(),
                activity: Activity::Idle,
                missing: None,
                analysed: HashMap::new(),
                mono: "monospace",
                selected: 0,
                view: View::Both,
                focus: cx.focus_handle(),
                editor: None,
                discard: None,
                highlight_epoch: 0,
                refocus: false,
                window_titled: "Pr00fview".into(),
                folder_trusted: true,
                contracts: ListState::new(0, ListAlignment::Top, px(300.)),
                function_at: Vec::new(),
                statements: StatementsView::default(),
                confirm_clear: false,
                modal_choice: 0,
                windows: Default::default(),
                kept: Default::default(),
                statement_filter: StatementFilter::default(),
                visible: Vec::new(),
                filtered: false,
            }
        });
        let timeout = cx.background_executor().timer(Duration::from_secs(5));
        cx.spawn(async move |cx| {
            timeout.await;
            cx.update(|cx| cx.quit());
        })
        .detach();
        let first_root = root.clone();
        cx.observe(&view, move |entity, cx| {
            let v = entity.read(cx);
            if v.activity != Activity::Idle || v.open_pending() || v.session.rejudging() {
                return;
            }
            // A project opens no file by itself.
            if v.current.is_none() {
                if !v.targets.is_empty() {
                    entity.update(cx, |v, cx| v.open_target(0, cx));
                }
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
            if (
                v.session.workspace(),
                v.root.as_ref(),
                v.session.verdict_epoch(),
            ) != (expected.0, Some(expected.1), expected.2)
            {
                return;
            }
            let visible = v.session.visible(v.activity, false);
            observed.borrow_mut().push((
                visible.first().map(|verdict| verdict.status()),
                v.session
                    .evidence()
                    .run
                    .as_ref()
                    .and_then(|run| run.error.clone()),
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

/// A review of one function with a contract per name.
fn review_with_all(names: &[&str]) -> Review {
    let mut review = review_with(names[0]);
    review.linked[0].contracts = names
        .iter()
        .enumerate()
        .map(|(i, n)| Theorem {
            name: (*n).into(),
            line: i + 1,
            statement: "stmt".into(),
            has_sorry: false,
        })
        .collect();
    review.statement_spans = vec![vec![vec![]; names.len()]];
    review
}

/// Two current theorems: `t` changed, `u` new; the baseline holds `t`, `u0` and `gone`.
fn two_pending_check() -> StatementCheck {
    let mut check = statement_check("t", StatementState::Changed);
    check.names = vec!["t".into(), "u".into()];
    check.report.theorems = vec![StatementState::Changed, StatementState::New];
    check.report.removed = vec!["gone".into()];
    check.snapshot = vec![("t".into(), "new".into()), ("u".into(), "stmt".into())];
    check.baseline = Some(vec![
        ("t".into(), "old".into()),
        ("gone".into(), "g".into()),
    ]);
    check
}

#[test]
fn accepting_one_writes_only_that_change_rechecks_and_leaves_review_states_alone() {
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    let accepted = Arc::new(AtomicBool::new(false));
    let written = Arc::new(std::sync::Mutex::new(Vec::new()));
    let writes = written.clone();
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("statements-accept-one-workspace");
        let flag = accepted.clone();
        let mut services = services_with(
            Arc::new(|_| Ok(review_with_all(&["t", "u"]))),
            Arc::new(move |_, _| {
                let mut check = two_pending_check();
                if flag.load(Ordering::SeqCst) {
                    // `t` was accepted; `u` and `gone` are still pending.
                    check.report.theorems[0] = StatementState::Unchanged;
                }
                Ok(check)
            }),
            Arc::new(|_, _, _| Err("accept all is not under test".into())),
            Arc::new(|_, _| Err("not under test".into())),
        );
        services.statements.accept_one = Arc::new(move |_, _, check, name| {
            let entries = accept_theorem(check.baseline.as_deref(), &check.snapshot, name)?;
            writes.lock().unwrap().push((name.to_string(), entries));
            accepted.store(true, Ordering::SeqCst);
            Ok(())
        });
        let targets = vec![target_at(&root, "src/a.rs")];
        let view = cx.new(|cx| test_view(services, &root, targets, cx));
        let mut before = None;
        let record = report.clone();
        cx.observe(&view, move |entity, cx| {
            let v = entity.read(cx);
            let states = review_states(&v.review, &[]);
            match (v.statements.state_of("t"), v.statements.state_of("u")) {
                (Some(StatementState::Changed), Some(StatementState::New)) if before.is_none() => {
                    before = Some(states);
                    entity.update(cx, |v, cx| v.start_accept_one("t".into(), cx));
                }
                (Some(StatementState::Unchanged), other) if before.is_some() => {
                    *record.borrow_mut() = Some((
                        before.take() == Some(states),
                        other,
                        v.notice.clone(),
                        v.statements.removed_offered(),
                    ));
                    cx.quit();
                }
                _ => {}
            }
        })
        .detach();
        stop_after(cx, 5000, |_| {});
        view.update(cx, |v, cx| v.open_target(0, cx));
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    assert_eq!(
        *seen.borrow(),
        Some((
            true,
            Some(StatementState::New),
            Some("Aceptado t".to_string()),
            vec!["gone".to_string()]
        ))
    );
    assert_eq!(
        *written.lock().unwrap(),
        vec![(
            "t".to_string(),
            vec![
                ("t".to_string(), "new".to_string()),
                ("gone".to_string(), "g".to_string())
            ]
        )],
        "only `t` changes; `u` is not added and `gone` stays"
    );
}

/// Two accepted theorems: `t` unchanged, `u` changed; the baseline holds both.
fn two_accepted_check() -> StatementCheck {
    let mut check = statement_check("t", StatementState::Unchanged);
    check.names = vec!["t".into(), "u".into()];
    check.report.theorems = vec![StatementState::Unchanged, StatementState::Changed];
    check.snapshot = vec![("t".into(), "a".into()), ("u".into(), "new".into())];
    check.baseline = Some(vec![("t".into(), "a".into()), ("u".into(), "b".into())]);
    check
}

#[test]
fn revoking_one_writes_only_that_removal_rechecks_and_leaves_the_rest_alone() {
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    let revoked = Arc::new(AtomicBool::new(false));
    let written = Arc::new(std::sync::Mutex::new(Vec::new()));
    let writes = written.clone();
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("statements-revoke-workspace");
        let flag = revoked.clone();
        let mut services = services_with(
            Arc::new(|_| Ok(review_with_all(&["t", "u"]))),
            Arc::new(move |_, _| {
                let mut check = two_accepted_check();
                if flag.load(Ordering::SeqCst) {
                    check.report.theorems[0] = StatementState::New;
                    check.baseline = Some(vec![("u".into(), "b".into())]);
                }
                Ok(check)
            }),
            Arc::new(|_, _, _| Err("accept all is not under test".into())),
            Arc::new(|_, _| Err("not under test".into())),
        );
        services.statements.revoke_one = Arc::new(move |_, _, check, name| {
            let entries = revoke_theorem(check.baseline.as_deref(), name)?;
            writes.lock().unwrap().push((name.to_string(), entries));
            revoked.store(true, Ordering::SeqCst);
            Ok(())
        });
        let targets = vec![target_at(&root, "src/a.rs")];
        let view = cx.new(|cx| test_view(services, &root, targets, cx));
        let mut before = None;
        let record = report.clone();
        cx.observe(&view, move |entity, cx| {
            let v = entity.read(cx);
            let states = review_states(&v.review, &[]);
            match (v.statements.state_of("t"), v.statements.state_of("u")) {
                (Some(StatementState::Unchanged), Some(StatementState::Changed))
                    if before.is_none() =>
                {
                    before = Some(states);
                    entity.update(cx, |v, cx| v.start_revoke("t".into(), cx));
                }
                (Some(StatementState::New), other) if before.is_some() => {
                    *record.borrow_mut() =
                        Some((before.take() == Some(states), other, v.notice.clone()));
                    cx.quit();
                }
                _ => {}
            }
        })
        .detach();
        stop_after(cx, 5000, |_| {});
        view.update(cx, |v, cx| v.open_target(0, cx));
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    assert_eq!(
        *seen.borrow(),
        Some((
            true,
            Some(StatementState::Changed),
            Some("Aceptación de t quitada".to_string())
        ))
    );
    assert_eq!(
        *written.lock().unwrap(),
        vec![("t".to_string(), vec![("u".to_string(), "b".to_string())])],
        "only `t` leaves the baseline"
    );
}

#[test]
fn clearing_needs_two_presses_and_both_removals_are_undone_by_start_undo() {
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    // 0 = accepted, 1 = cleared.
    let phase = Arc::new(AtomicUsize::new(0));
    let cleared = Arc::new(AtomicUsize::new(0));
    let clear_calls = cleared.clone();
    let total = cleared.clone();
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("statements-clear-workspace");
        let (on_check, on_clear, on_undo) = (phase.clone(), phase.clone(), phase);
        let mut services = services_with(
            Arc::new(|_| Ok(review_with_all(&["t", "u"]))),
            Arc::new(move |_, _| {
                let mut check = two_accepted_check();
                if on_check.load(Ordering::SeqCst) == 1 {
                    check.report.theorems = vec![StatementState::NoBaseline; 2];
                    check.baseline = None;
                    check.can_undo = true;
                }
                Ok(check)
            }),
            Arc::new(|_, _, _| Err("accept all is not under test".into())),
            Arc::new(move |_, _| {
                on_undo.store(0, Ordering::SeqCst);
                Ok(())
            }),
        );
        services.statements.clear_all = Arc::new(move |_, _, _| {
            clear_calls.fetch_add(1, Ordering::SeqCst);
            on_clear.store(1, Ordering::SeqCst);
            Ok(())
        });
        let targets = vec![target_at(&root, "src/a.rs")];
        let view = cx.new(|cx| test_view(services, &root, targets, cx));
        let (mut presses, mut before, mut undoing) = (None, None, false);
        let record = report.clone();
        let calls = cleared;
        cx.observe(&view, move |entity, cx| {
            let v = entity.read(cx);
            let states = review_states(&v.review, &[]);
            match v.statements.state_of("t") {
                Some(StatementState::Unchanged) if presses.is_none() => {
                    before = Some(states);
                    let first = entity.update(cx, |v, cx| {
                        v.press_clear(cx);
                        (calls.load(Ordering::SeqCst), v.confirm_clear)
                    });
                    presses = Some(first);
                    entity.update(cx, |v, cx| v.press_clear(cx));
                }
                Some(StatementState::NoBaseline) if !undoing => {
                    undoing = true;
                    entity.update(cx, |v, cx| v.start_undo(cx));
                }
                Some(StatementState::Unchanged) if undoing => {
                    *record.borrow_mut() = Some((
                        presses.take(),
                        before.take() == Some(states),
                        v.confirm_clear,
                    ));
                    cx.quit();
                }
                _ => {}
            }
        })
        .detach();
        stop_after(cx, 5000, |_| {});
        view.update(cx, |v, cx| v.open_target(0, cx));
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    assert_eq!(
        *seen.borrow(),
        Some((Some((0, true)), true, false)),
        "the first press only arms; nothing is written until the second"
    );
    assert_eq!(total.load(Ordering::SeqCst), 1, "cleared exactly once");
}

#[test]
fn the_pending_filter_shows_only_pending_functions_follows_accepts_and_leaves_states_alone() {
    let seen = Rc::new(RefCell::new(Vec::<String>::new()));
    let log = seen.clone();
    let accepted = Arc::new(AtomicBool::new(false));
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("statements-filter-workspace");
        let flag = accepted.clone();
        let mut services = services_with(
            Arc::new(|_| Ok(review_for_filter())),
            Arc::new(move |_, _| {
                Ok(filter_check(if flag.load(Ordering::SeqCst) {
                    StatementState::Unchanged
                } else {
                    StatementState::Changed
                }))
            }),
            Arc::new(|_, _, _| Err("not under test".into())),
            Arc::new(|_, _| Err("not under test".into())),
        );
        let done = accepted.clone();
        services.statements.accept_one = Arc::new(move |_, _, _, _| {
            done.store(true, Ordering::SeqCst);
            Ok(())
        });
        let targets = vec![target_at(&root, "src/a.rs")];
        let view = cx.new(|cx| test_view(services, &root, targets, cx));
        let mut stage = 0;
        let mut states_before = None;
        let record = log.clone();
        cx.observe(&view, move |entity, cx| {
            let line = |v: &ReviewView, what: &str| {
                format!(
                    "{what}: visible={:?} items={} selected={} footer={:?}",
                    v.visible,
                    v.contracts.item_count(),
                    v.selected,
                    selection_text(v.filtered, &v.visible, v.selected, v.review.linked.len()),
                )
            };
            let v = entity.read(cx);
            match stage {
                0 if v.statements.state_of("b") == Some(StatementState::Changed) => {
                    stage = 1;
                    states_before = Some(review_states(&v.review, &[]));
                    record.borrow_mut().push(line(v, "all"));
                    entity.update(cx, |v, cx| {
                        v.set_statement_filter(StatementFilter::Pending, cx)
                    });
                }
                1 if v.statement_filter == StatementFilter::Pending => {
                    stage = 2;
                    record.borrow_mut().push(line(v, "pending"));
                    entity.update(cx, |v, cx| {
                        v.move_selection(1, cx);
                        v.move_selection(1, cx); // at the end: stays
                    });
                    record.borrow_mut().push(line(entity.read(cx), "down"));
                    entity.update(cx, |v, cx| v.move_selection(-1, cx));
                    record.borrow_mut().push(line(entity.read(cx), "up"));
                    // A function the filter hides can still be selected, e.g. from the Rust pane.
                    entity.update(cx, |v, cx| v.select(0, View::Lean, cx));
                    record.borrow_mut().push(line(entity.read(cx), "hidden"));
                    entity.update(cx, |v, cx| v.select(1, View::Rust, cx));
                    entity.update(cx, |v, cx| v.start_accept_one("b".into(), cx));
                }
                2 if v.statements.state_of("b") == Some(StatementState::Unchanged) => {
                    stage = 3;
                    record.borrow_mut().push(line(v, "accepted"));
                    record.borrow_mut().push(format!(
                        "states untouched: {}",
                        states_before.take() == Some(review_states(&v.review, &[]))
                    ));
                    entity.update(cx, |v, cx| v.set_statement_filter(StatementFilter::All, cx));
                    record.borrow_mut().push(line(entity.read(cx), "all again"));
                    cx.quit();
                }
                _ => {}
            }
        })
        .detach();
        stop_after(cx, 5000, |_| {});
        view.update(cx, |v, cx| v.open_target(0, cx));
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    assert_eq!(
        *seen.borrow(),
        [
            "all: visible=[0, 1, 2, 3] items=4 selected=0 footer=Some(\"Función 1 de 4\")",
            // `f0` is hidden, so the selection moves to the nearest visible function.
            "pending: visible=[1, 2] items=2 selected=1 footer=Some(\"Función 1 de 2 (filtrado)\")",
            "down: visible=[1, 2] items=2 selected=2 footer=Some(\"Función 2 de 2 (filtrado)\")",
            "up: visible=[1, 2] items=2 selected=1 footer=Some(\"Función 1 de 2 (filtrado)\")",
            "hidden: visible=[1, 2] items=2 selected=0 footer=Some(\"Función – de 2 (filtrado)\")",
            // `b` was accepted: `f1` has nothing pending any more and the selection moves on.
            "accepted: visible=[2] items=1 selected=2 footer=Some(\"Función 1 de 1 (filtrado)\")",
            "states untouched: true",
            "all again: visible=[0, 1, 2, 3] items=4 selected=2 footer=Some(\"Función 3 de 4\")",
        ]
    );
}
