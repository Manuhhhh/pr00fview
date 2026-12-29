//! Saving, closing and reloading files that change outside.

use super::*;

#[test]
fn a_zoom_or_wrap_choice_is_stored_and_the_last_one_stays() {
    static STORED: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());
    gpui_platform::headless().run(|cx| {
        let view = cx.new(|cx| {
            let mut view = plain_view(&PathBuf::from("preferences-workspace"), "", cx);
            let services = Arc::get_mut(&mut view.services).unwrap();
            services.save_preference = |name, value| {
                STORED.lock().unwrap().push((name.into(), value.into()));
                Ok(())
            };
            view
        });
        view.update(cx, |v, cx| {
            v.apply_zoom(settings::Zoom::In, cx);
            v.apply_zoom(settings::Zoom::In, cx);
            v.choose_wrap(true, cx);
        });
        stop_after(cx, 500, |_| {
            settings::set_zoom(settings::DEFAULT_ZOOM);
            settings::set_wrapped(false);
        });
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    let stored = STORED.lock().unwrap();
    let last = |name: &str| {
        stored
            .iter()
            .rev()
            .find(|(stored, _)| stored == name)
            .map(|(_, value)| value.as_str())
    };
    assert_eq!((last("zoom"), last("wrap")), (Some("120"), Some("on")));
}

fn draft_text(v: &ReviewView, cx: &Context<ReviewView>) -> String {
    v.editor.as_ref().unwrap().editor.read(cx).text().to_owned()
}

#[test]
fn an_outside_change_reloads_a_clean_file_and_keeps_the_cursor() {
    with_open_file(
        PathBuf::from("demo"),
        "one\ntwo\n",
        false,
        vec![
            Box::new(|v, files, cx| {
                let editor = v.editor.as_ref().unwrap().editor.clone();
                editor.update(cx, |e, cx| e.go_to_in(1, 1..1, cx));
                *files.0.lock().unwrap() = "zero\ntwelve\n".into();
                v.recheck_disk(cx);
                true
            }),
            Box::new(|v, _, cx| {
                if draft_text(v, cx) != "zero\ntwelve\n" {
                    return false;
                }
                let editor = v.editor.as_ref().unwrap().editor.clone();
                editor.update(cx, |e, cx| e.type_text("|", cx));
                assert_eq!(draft_text(v, cx), "zero\nt|welve\n");
                true
            }),
        ],
    );
}

#[test]
fn saving_over_an_outside_change_asks_and_only_then_overwrites() {
    let edit = |v: &mut ReviewView, files: &MemoryProject, cx: &mut Context<ReviewView>| {
        let editor = v.editor.as_ref().unwrap().editor.clone();
        editor.update(cx, |e, cx| e.type_text("mine ", cx));
        *files.0.lock().unwrap() = "theirs".into();
        v.save(cx);
        true
    };
    with_open_file(
        PathBuf::from("demo"),
        "text",
        false,
        vec![
            Box::new(edit),
            Box::new(|v, files, cx| {
                let Some(Pending::Overwrite { theirs: seen, .. }) = v.discard.clone() else {
                    return false;
                };
                assert_eq!(seen, "theirs");
                assert_eq!(*files.0.lock().unwrap(), "theirs");
                // Another change while the question is open is asked about again.
                *files.0.lock().unwrap() = "newer".into();
                v.confirm_discard(cx);
                true
            }),
            Box::new(|v, files, cx| {
                let Some(Pending::Overwrite { theirs: seen, .. }) = v.discard.clone() else {
                    return false;
                };
                assert_eq!(seen, "newer");
                assert_eq!(*files.0.lock().unwrap(), "newer");
                v.confirm_discard(cx);
                true
            }),
            Box::new(|v, files, cx| {
                if v.notice.as_deref() != Some(SAVED_NOTICE) {
                    return false;
                }
                assert_eq!(*files.0.lock().unwrap(), "mine text");
                assert!(!v.draft_modified(cx));
                true
            }),
        ],
    );
}

/// Opens a second file beside `Proof.lean`, edits `edited` and closes it, then runs `rest`.
fn closing_an_edit_of(edited: &'static str, rest: Vec<FileStep>) {
    let window = move || WindowRef::File(PathBuf::from("demo").join(edited));
    let mut steps: Vec<FileStep> = vec![
        Box::new(move |v, _, cx| {
            if edited == "Proof.lean" {
                let editor = v.editor.as_ref().unwrap().editor.clone();
                editor.update(cx, |e, cx| e.type_text("mine ", cx));
            }
            true
        }),
        // Its own step, as in the app: the edit is delivered before the next open.
        Box::new(|v, _, cx| {
            v.windows.beside = true;
            v.open_document(None, PathBuf::from("demo/Other.lean"), None, cx);
            true
        }),
        Box::new(move |v, _, cx| {
            let draft = v.editor.as_ref().unwrap();
            if !draft.path.ends_with("Other.lean") {
                return false;
            }
            assert_eq!(v.windows.files.len(), 2);
            if edited == "Other.lean" {
                let editor = draft.editor.clone();
                editor.update(cx, |e, cx| e.type_text("mine ", cx));
            }
            v.close_file(window(), cx);
            assert_eq!(v.discard, Some(Pending::CloseFile(window())));
            // Enter saves.
            assert_eq!(v.modal_choice, SAVE_CHOICE);
            true
        }),
    ];
    steps.extend(rest);
    with_open_file(PathBuf::from("demo"), "text", false, steps);
}

/// The edit was written, its window is gone and `left` is on screen.
fn saved_and_closed(left: &'static str) -> FileStep {
    Box::new(move |v, files, cx| {
        if v.windows.files.len() != 1 || !v.editor.as_ref().unwrap().path.ends_with(left) {
            return false;
        }
        assert_eq!(*files.0.lock().unwrap(), "mine text");
        assert_eq!((&v.discard, v.unsaved_file(cx)), (&None, None));
        true
    })
}

#[test]
fn saving_from_the_close_question_writes_the_file_and_closes_it() {
    for (edited, left) in [("Other.lean", "Proof.lean"), ("Proof.lean", "Other.lean")] {
        closing_an_edit_of(
            edited,
            vec![
                Box::new(|v, _, cx| {
                    v.save_and_close(cx);
                    true
                }),
                saved_and_closed(left),
            ],
        );
    }
}

#[test]
fn a_close_that_would_overwrite_asks_again_and_keeps_the_window_until_then() {
    for (edited, left) in [("Other.lean", "Proof.lean"), ("Proof.lean", "Other.lean")] {
        closing_an_edit_of(
            edited,
            vec![
                Box::new(|v, files, cx| {
                    *files.0.lock().unwrap() = "theirs".into();
                    v.save_and_close(cx);
                    true
                }),
                Box::new(move |v, files, cx| {
                    let Some(Pending::Overwrite { path, .. }) = &v.discard else {
                        return false;
                    };
                    assert!(path.ends_with(edited));
                    assert_eq!(*files.0.lock().unwrap(), "theirs");
                    assert_eq!(v.windows.files.len(), 2);
                    v.confirm_discard(cx);
                    true
                }),
                saved_and_closed(left),
            ],
        );
    }
}

#[test]
fn an_outside_change_is_noticed_without_leaving_the_window() {
    with_open_file(
        PathBuf::from("demo"),
        "before",
        true,
        vec![
            Box::new(|_, files, _| {
                *files.0.lock().unwrap() = "after".into();
                true
            }),
            Box::new(|v, _, cx| draft_text(v, cx) == "after"),
        ],
    );
}

#[test]
fn taking_their_version_clears_the_kept_draft_notice() {
    with_open_file(
        PathBuf::from("demo"),
        "text",
        false,
        vec![
            Box::new(|v, files, cx| {
                let editor = v.editor.as_ref().unwrap().editor.clone();
                editor.update(cx, |e, cx| e.type_text("mine ", cx));
                *files.0.lock().unwrap() = "theirs".into();
                true
            }),
            // A later turn, so the edit's own change event has been delivered.
            Box::new(|v, _, cx| {
                v.recheck_disk(cx);
                true
            }),
            Box::new(|v, _, cx| {
                if v.notice.is_none() {
                    return false;
                }
                v.ask(Pending::Discard, cx);
                v.confirm_discard(cx);
                true
            }),
            Box::new(|v, _, cx| {
                v.recheck_disk(cx);
                true
            }),
            Box::new(|v, _, cx| {
                if draft_text(v, cx) != "theirs" {
                    return false;
                }
                assert_eq!(v.notice, None);
                true
            }),
        ],
    );
}

#[test]
fn an_outside_change_reloads_the_theorem_list_of_an_open_lean_file() {
    let files = Arc::new(MemoryProject::default());
    *files.0.lock().unwrap() = "a".into();
    let counts = Rc::new(RefCell::new((0, 0)));
    let report = counts.clone();
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("demo");
        let mut services = services_with(
            Arc::new(|_| unreachable!()),
            Arc::new(|_, _| unreachable!()),
            Arc::new(|_, _, _| unreachable!()),
            Arc::new(|_, _| unreachable!()),
        );
        services.navigation = files.clone();
        // One theorem per line of the file.
        services.declarations = |text| pr00fview_core::domain::symbols::LeanScan {
            theorems: {
                text.lines()
                    .enumerate()
                    .map(|(i, name)| pr00fview_core::domain::symbols::Theorem {
                        name: name.into(),
                        line: i + 1,
                        statement: String::new(),
                        has_sorry: false,
                    })
                    .collect()
            },
            unsupported: vec![],
        };
        let view = cx.new(|cx| test_view(services, &root, vec![], cx));
        view.update(cx, |v, cx| {
            v.nav.has_lean = true;
            v.open_document(None, root.join("Proof.lean"), None, cx)
        });
        let driven = view.clone();
        cx.spawn(async move |cx| {
            let listed = |cx: &mut App| driven.read(cx).nav.catalog.visible.len();
            until(cx, "the theorem is listed", |cx| listed(cx) == 1).await;
            driven.update(cx, |v, cx| {
                report.borrow_mut().0 = v.nav.catalog.visible.len();
                *files.0.lock().unwrap() = "a\nb".into();
                v.recheck_disk(cx);
            });
            until(cx, "the new theorem is listed", |cx| listed(cx) == 2).await;
            driven.update(cx, |v, _| {
                report.borrow_mut().1 = v.nav.catalog.visible.len()
            });
            cx.update(|cx| cx.quit());
        })
        .detach();
        stop_after(cx, 4000, move |_| drop(view));
    });
    assert_eq!(*counts.borrow(), (1, 2));
}
