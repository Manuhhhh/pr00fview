//! Theorem navigation and the drafts of open files.

use super::*;

/// Opens target 0 of a two-file workspace and runs `steps` at 300 ms intervals.
fn with_open_draft(steps: Vec<Step>) {
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("draft-workspace");
        let targets = vec![target_at(&root, "src/a.rs"), target_at(&root, "src/b.rs")];
        let services = services_with(
            Arc::new(|_| Ok(review_with("t"))),
            Arc::new(|_, _| Err("not under test".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        let view = cx.new(|cx| test_view(services, &root, targets, cx));
        view.update(cx, |v, cx| v.open_target(0, cx));
        cx.spawn(async move |cx| {
            for step in steps {
                until(cx, "the file is open", |cx| opened(view.read(cx))).await;
                cx.update(|cx| step(&view, cx));
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#[test]
fn clicking_a_theorem_reveals_rust_and_repeat_clicks_keep_the_preview() {
    with_open_draft(vec![Box::new(|view, cx| {
        view.update(cx, |v, cx| {
            v.view = View::Lean;
            let key = summary::Key::Linked {
                target: 0,
                function: 0,
                contract: 0,
            };
            for _ in 0..2 {
                v.activate_theorem(&key, 0, cx);
                assert!(v.view == View::Both);
                assert!(v.nav.catalog.preview.contains(&key));
                let editor = &v.editor.as_ref().unwrap().editor;
                assert!(editor.read(cx).has_selection());
                editor.update(cx, |e, cx| e.deselect(cx));
            }
        });
    })]);
}

#[test]
fn a_theorem_follows_a_moved_definition_without_replacing_the_draft() {
    with_open_draft(vec![
        Box::new(|view, cx| {
            view.update(cx, |v, cx| {
                Arc::get_mut(&mut v.services).unwrap().functions = |text| {
                    assert_eq!(text, "// edited\nfn f() {}");
                    vec![RustFn {
                        name: "f".into(),
                        line: 2,
                    }]
                };
                v.editor
                    .as_ref()
                    .unwrap()
                    .editor
                    .update(cx, |e, cx| e.type_text("// edited\n", cx));
            });
        }),
        Box::new(|view, cx| {
            view.update(cx, |v, cx| {
                v.activate_theorem(
                    &summary::Key::Linked {
                        target: 0,
                        function: 0,
                        contract: 0,
                    },
                    0,
                    cx,
                )
            });
        }),
        Box::new(|view, cx| {
            let v = view.read(cx);
            let editor = v.editor.as_ref().unwrap().editor.clone();
            assert!(v.draft_modified(cx) && v.discard.is_none());
            assert_eq!(editor.read(cx).text(), "// edited\nfn f() {}");
            editor.update(cx, |e, cx| e.type_text("replacement", cx));
            assert_eq!(editor.read(cx).text(), "// edited\nreplacement");
        }),
    ]);
}

#[test]
fn a_definition_jump_rechecks_links_before_replacing_the_open_file() {
    with_open_draft(vec![
        Box::new(|view, cx| {
            view.update(cx, |v, cx| {
                let mut theorem = v.review.linked[0].contracts[0].clone();
                theorem.statement = "changed".into();
                v.open_at(1, Some(Jump::Definition(theorem)), cx);
            });
        }),
        Box::new(|view, cx| {
            view.update(cx, |v, cx| {
                assert_eq!(v.current, Some(0));
                v.nav.catalog.all = true;
                let theorem = v.review.linked[0].contracts[0].clone();
                v.open_at(1, Some(Jump::Definition(theorem)), cx);
            });
        }),
        Box::new(|view, cx| {
            let v = view.read(cx);
            assert_eq!(v.current, Some(1));
            assert!(v.editor.as_ref().unwrap().editor.read(cx).has_selection());
            let mut ambiguous = v.review.clone();
            ambiguous.linked.push(v.review.linked[0].clone());
            assert!(catalog::definition(&ambiguous, &v.review.linked[0].contracts[0]).is_none());
        }),
    ]);
}

/// A discard accepted for a file that then cannot be read is not owed to a later one.
#[test]
fn a_failed_open_never_makes_the_next_one_drop_the_draft() {
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("draft-workspace");
        let targets = ["src/a.rs", "src/bad.rs", "src/b.rs"]
            .map(|path| target_at(&root, path))
            .to_vec();
        let services = services_with(
            Arc::new(|t| {
                if t.rust.ends_with("src/bad.rs") {
                    Err(io::Error::other("unreadable"))
                } else {
                    Ok(review_with("t"))
                }
            }),
            Arc::new(|_, _| Err("not under test".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        let view = cx.new(|cx| test_view(services, &root, targets, cx));
        view.update(cx, |v, cx| v.open_target(0, cx));
        cx.spawn(async move |cx| {
            let settled = async |cx: &mut gpui::AsyncApp| {
                until(cx, "the open ended", |cx| opened(view.read(cx))).await;
            };
            settled(cx).await;
            cx.update(|cx| {
                let draft = view.read(cx).editor.as_ref().unwrap().editor.clone();
                draft.update(cx, |e, cx| e.type_text("// edited\n", cx));
            });
            settled(cx).await;
            cx.update(|cx| {
                view.update(cx, |v, cx| {
                    v.windows.replacing = true;
                    v.open_target(1, cx);
                });
            });
            settled(cx).await;
            cx.update(|cx| view.update(cx, |v, cx| v.open_target(2, cx)));
            settled(cx).await;
            cx.update(|cx| {
                let v = view.read(cx);
                *report.borrow_mut() = Some(v.unsaved_file(cx));
                cx.quit();
            });
        })
        .detach();
    });
    assert_eq!(
        seen.borrow_mut().take().expect("observed"),
        Some(PathBuf::from("draft-workspace/src/a.rs"))
    );
}

#[test]
fn each_open_file_keeps_its_draft_and_closing_an_edited_one_asks() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let report = |seen: &Rc<RefCell<Vec<String>>>| {
        let seen = seen.clone();
        move |view: &Entity<ReviewView>, cx: &mut App| {
            let v = view.read(cx);
            let text = v
                .editor
                .as_ref()
                .map(|d| d.editor.read(cx).text().to_owned());
            seen.borrow_mut().push(format!(
                "current={:?} windows={} text={text:?} asking={}",
                v.current,
                v.windows.files.len(),
                v.discard.is_some(),
            ));
        }
    };
    let (first, second, third, fourth) =
        (report(&seen), report(&seen), report(&seen), report(&seen));
    with_open_draft(vec![
        Box::new(|view, cx| {
            let draft = view.read(cx).editor.as_ref().unwrap().editor.clone();
            draft.update(cx, |e, cx| e.type_text("// edited\n", cx));
        }),
        // Its own step, as in the app: the edit is delivered before the next open.
        Box::new(|view, cx| view.update(cx, |v, cx| v.request_open_target(1, cx))),
        Box::new(move |view, cx| {
            first(view, cx);
            view.update(cx, |v, cx| v.request_open_target(0, cx));
        }),
        Box::new(move |view, cx| {
            second(view, cx);
            let path = view.read(cx).editor.as_ref().unwrap().path.clone();
            view.update(cx, |v, cx| {
                v.close_file(crate::ui::windows::WindowRef::File(path), cx)
            });
        }),
        Box::new(move |view, cx| {
            third(view, cx);
            view.update(cx, |v, cx| v.confirm_discard(cx));
        }),
        Box::new(move |view, cx| fourth(view, cx)),
    ]);
    let edited = "text=Some(\"// edited\\nfn f() {}\")";
    assert_eq!(
        *seen.borrow(),
        [
            "current=Some(1) windows=2 text=Some(\"fn f() {}\") asking=false".to_owned(),
            format!("current=Some(0) windows=2 {edited} asking=false"),
            format!("current=Some(0) windows=2 {edited} asking=true"),
            "current=Some(1) windows=1 text=Some(\"fn f() {}\") asking=false".to_owned(),
        ]
    );
}

#[test]
fn discarding_asks_first_and_only_the_confirmation_restores_the_saved_text() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let (a, b, c) = (seen.clone(), seen.clone(), seen.clone());
    with_open_draft(vec![
        Box::new(move |view, cx| {
            let draft = view.read(cx).editor.as_ref().unwrap().editor.clone();
            draft.update(cx, |e, cx| e.type_text("x", cx));
            view.update(cx, |v, cx| v.ask(Pending::Discard, cx));
            a.borrow_mut().push(format!(
                "asked: {:?} {:?}",
                view.read(cx).discard,
                draft.read(cx).text()
            ));
        }),
        Box::new(move |view, cx| {
            // «Cancelar» (window-less path): the answer is dropped, the text stays.
            view.update(cx, |v, _| v.discard = None);
            let draft = view.read(cx).editor.as_ref().unwrap().editor.clone();
            b.borrow_mut()
                .push(format!("cancelled: {:?}", draft.read(cx).text()));
            view.update(cx, |v, cx| v.ask(Pending::Discard, cx));
            view.update(cx, |v, cx| v.confirm_discard(cx));
            let editor = draft.read(cx);
            c.borrow_mut().push(format!(
                "confirmed: {:?} modified={} discard={:?}",
                editor.text(),
                editor.modified(),
                view.read(cx).discard
            ));
        }),
    ]);
    assert_eq!(
        *seen.borrow(),
        [
            "asked: Some(Discard) \"xfn f() {}\"",
            "cancelled: \"xfn f() {}\"",
            "confirmed: \"fn f() {}\" modified=false discard=None"
        ]
    );
}

#[test]
fn theorem_search_must_match_the_same_contract_as_pending() {
    gpui_platform::headless().run(|cx| {
        let services = services_with(
            Arc::new(|_| unreachable!()),
            Arc::new(|_, _| unreachable!()),
            Arc::new(|_, _, _| unreachable!()),
            Arc::new(|_, _| unreachable!()),
        );
        let view = cx.new(|cx| test_view(services, Path::new("demo"), vec![], cx));
        view.update(cx, |v, cx| {
            let mut review = review_for_filter();
            review.linked[1].contracts[0].statement = "∀ n, n ≥ 0".into();
            v.show_review(Some(0), review);
            v.statements = StatementsView::from_result(Ok(filter_check(StatementState::Changed)));
            v.set_statement_filter(StatementFilter::Pending, cx);
            v.search_theorems("C", cx);
            assert!(v.visible.is_empty());
            v.search_theorems("≥ 0", cx);
            assert_eq!(v.visible, [1]);
            v.search_theorems("", cx);
            assert_eq!(v.visible, [1, 2]);
        });
        stop_after(cx, 10, |_| {});
    });
}

#[test]
fn workspace_text_is_editable_and_saved_without_rust_analysis() {
    let files = Arc::new(MemoryProject::default());
    *files.0.lock().unwrap() = "theorem".into();
    let disk = files.clone();
    let saved = Rc::new(RefCell::new(false));
    let report = saved.clone();
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("demo");
        let mut services = services_with(
            Arc::new(|_| unreachable!()),
            Arc::new(|_, _| unreachable!()),
            Arc::new(|_, _, _| unreachable!()),
            Arc::new(|_, _| unreachable!()),
        );
        services.navigation = disk.clone();
        services.save = Arc::new(move |root, path, before, edited| {
            assert_eq!(path, root.unwrap().join("Proof.lean"));
            let mut text = disk.0.lock().unwrap();
            assert_eq!(*text, before);
            *text = edited.into();
            Ok(())
        });
        let view = cx.new(|cx| test_view(services, &root, vec![], cx));
        let mut edited = false;
        cx.observe(&view, move |entity, cx| {
            let v = entity.read(cx);
            let Some(draft) = v.editor.as_ref() else {
                return;
            };
            if !edited {
                edited = true;
                draft
                    .editor
                    .clone()
                    .update(cx, |e, cx| e.type_text("-- ", cx));
                entity.update(cx, |v, cx| v.save(cx));
            } else if v.notice.as_deref() == Some(SAVED_NOTICE) {
                *report.borrow_mut() = v.current.is_none()
                    && v.review.linked.is_empty()
                    && v.session.evidence().needs_run
                    && !v.draft_modified(cx);
                cx.quit();
            }
        })
        .detach();
        view.update(cx, |v, cx| {
            v.open_document(None, root.join("Proof.lean"), None, cx)
        });
        stop_after(cx, 5000, move |_| drop(view));
    });
    assert!(*saved.borrow());
    assert_eq!(*files.0.lock().unwrap(), "-- theorem");
}

#[test]
fn the_panel_is_only_the_editor_when_no_theorem_pane_is_available() {
    use pr00fview_core::{application::panel::Layout as PanelLayout, domain::panel::Category};
    let seen = Rc::new(RefCell::new(Vec::new()));
    let report = seen.clone();
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("panel-layout-workspace");
        let services = || {
            services_with(
                Arc::new(|_| Ok(review_with("t"))),
                Arc::new(|_, _| Ok(statement_check("t", StatementState::Unchanged))),
                Arc::new(|_, _, _| Ok(())),
                Arc::new(|_, _| Ok(())),
            )
        };
        let observe = |view: &ReviewView| {
            report
                .borrow_mut()
                .push((view.has_theorems(), view.panel_layout()));
        };
        // A Rust-only folder: nothing to show beside the code.
        let rust_only =
            cx.new(|cx| test_view(services(), &root, vec![target_at(&root, "src/a.rs")], cx));
        observe(rust_only.read(cx));
        // Lean specs found by the catalog scan, without a linked contract.
        let catalog = cx.new(|cx| test_view(services(), &root, vec![], cx));
        catalog.update(cx, |v, _| v.nav.has_lean = true);
        observe(catalog.read(cx));
        // A linked Lean contract for the open file.
        let mut linked = target_at(&root, "src/b.rs");
        linked.lean = vec!["v/B.lean".into()];
        let contract = cx.new(|cx| test_view(services(), &root, vec![linked], cx));
        contract.update(cx, |v, _| v.current = Some(0));
        observe(contract.read(cx));
        stop_after(cx, 50, |_| {});
        cx.on_app_quit(move |_| {
            let _ = (&rust_only, &catalog, &contract);
            async {}
        })
        .detach();
    });
    assert_eq!(
        *seen.borrow(),
        vec![
            (false, PanelLayout::Editor),
            (true, PanelLayout::List(Category::Theorems)),
            (true, PanelLayout::List(Category::Theorems)),
        ]
    );
}
