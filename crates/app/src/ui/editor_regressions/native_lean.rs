use super::gathered_panel::{later, many};
use super::*;
use pr00fview_core::{
    application::panel::Layout as PanelLayout,
    domain::{
        panel::{Category, Mode},
        symbols::Theorem,
    },
};

fn services(mode: Mode, manual: &[&str]) -> Services {
    let manual: Vec<PathBuf> = manual.iter().map(PathBuf::from).collect();
    let prefs = super::super::extensions::Prefs::from([("lean".to_string(), (mode, manual))]);
    let mut services = services_with(
        Arc::new(|_| Err(io::Error::other("no Rust target"))),
        Arc::new(|_, _| Err("not under test".into())),
        Arc::new(|_, _, _| Ok(())),
        Arc::new(|_, _| Ok(())),
    );
    // Any provider makes the app read the stored preferences.
    services.providers = Arc::new(vec![many("vitest", Category::Tests, 0, 0)]);
    services.load_prefs = Arc::new(move |_| (prefs.clone(), vec![]));
    services.declarations = |_| pr00fview_core::domain::symbols::LeanScan {
        theorems: {
            vec![Theorem {
                name: "t".into(),
                line: 1,
                statement: ": True".into(),
                has_sorry: false,
            }]
        },
        unsupported: vec![],
    };
    services
}

/// A project whose only file is `A.lean`, listing the whole project's theorems.
fn open(
    services: Services,
    targets: bool,
    script: impl FnOnce(&Entity<ReviewView>, &mut App) + 'static,
) {
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("native-lean-workspace");
        let targets = if targets {
            let mut target = target_at(&root, "src/b.rs");
            target.lean = vec![root.join("A.lean")];
            vec![target]
        } else {
            vec![]
        };
        let linked = !targets.is_empty();
        let view = cx.new(|cx| test_view(services, &root, targets, cx));
        view.update(cx, |v, cx| {
            v.current = linked.then_some(0);
            v.nav.files = Arc::new(vec!["A.lean".into()]);
            v.nav.has_lean = true;
            v.nav.catalog.all = true;
            v.load_extension_prefs(cx);
        });
        let scripted = view.clone();
        let watched = view.clone();
        let loaded = move |cx: &mut App| {
            let v = watched.read(cx);
            !v.ext.pending && v.ext.local_flint.is_some()
        };
        when(cx, "the extensions are loaded", loaded, move |cx| {
            script(&scripted, cx);
            stop_after(cx, 600, |_| {});
        });
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
}

fn observe<T: 'static>(
    services: Services,
    targets: bool,
    read: impl FnOnce(&ReviewView) -> T + 'static,
) -> T {
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    open(services, targets, move |view, cx| {
        *report.borrow_mut() = Some(read(view.read(cx)));
    });
    seen.borrow_mut().take().expect("observed")
}

fn state(v: &ReviewView) -> (PanelLayout, bool, usize) {
    (
        v.panel_layout(),
        v.using_catalog(),
        v.nav.catalog.visible.len(),
    )
}

#[test]
fn automatic_lists_a_pure_lean_project() {
    assert_eq!(
        observe(services(Mode::Auto, &[]), false, state),
        (PanelLayout::List(Category::Theorems), true, 1)
    );
}

#[test]
fn the_catalog_says_where_reading_stopped() {
    let mut fake = services(Mode::Auto, &[]);
    fake.declarations = |_| pr00fview_core::domain::symbols::LeanScan {
        theorems: vec![],
        unsupported: vec![pr00fview_core::domain::symbols::Unsupported {
            line: 3,
            reason: "unterminated string",
            stops: true,
        }],
    };
    let gaps = observe(fake, false, |v| {
        v.nav
            .catalog
            .unread
            .iter()
            .map(|gap| (gap.path.clone(), gap.line, gap.stops))
            .collect::<Vec<_>>()
    });
    assert_eq!(gaps, [(PathBuf::from("A.lean"), 3, true)]);
}

#[test]
fn a_pinned_file_window_cannot_be_closed() {
    let seen = Rc::new(RefCell::new(vec![]));
    let report = seen.clone();
    let mut fake = services(Mode::Auto, &[]);
    fake.load_first = Arc::new(|_| Ok(review_with("t")));
    open(fake, true, move |view, cx| {
        view.update(cx, |v, cx| v.open_target(0, cx));
        let view = view.clone();
        when(
            cx,
            "the file is open",
            {
                let seen = view.clone();
                move |cx: &mut App| {
                    let v = seen.read(cx);
                    opened(v)
                }
            },
            move |cx| {
                view.update(cx, |v, cx| {
                    let path = v.editor.as_ref().expect("open file").path.clone();
                    let window = crate::ui::windows::WindowRef::File(path.clone());
                    v.toggle_pin(window.clone(), cx);
                    v.close_file(window.clone(), cx);
                    report.borrow_mut().push(v.windows.files.len());
                    v.toggle_pin(window.clone(), cx);
                    v.close_file(window, cx);
                    report.borrow_mut().push(v.windows.files.len());
                });
                cx.quit();
            },
        );
    });
    assert_eq!(*seen.borrow(), [1, 0]);
}

#[test]
fn terminals_leave_the_draft_alone_and_outlive_a_project_change() {
    let seen = Rc::new(RefCell::new(vec![]));
    let report = seen.clone();
    let mut fake = services(Mode::Auto, &[]);
    fake.load_first = Arc::new(|_| Ok(review_with("t")));
    open(fake, true, move |view, cx| {
        view.update(cx, |v, cx| v.open_target(0, cx));
        let view = view.clone();
        when(
            cx,
            "the file is open",
            {
                let seen = view.clone();
                move |cx: &mut App| {
                    let v = seen.read(cx);
                    opened(v)
                }
            },
            move |cx| {
                view.update(cx, |v, cx| {
                    let editor = v.editor.as_ref().expect("open file").editor.clone();
                    editor.update(cx, |e, cx| e.type_text("draft", cx));
                    let text = |cx: &App| editor.read(cx).text().to_string();
                    let before = text(cx);

                    v.add_terminal(cx);
                    let second = v.add_terminal(cx);
                    let tab = v.terminals.sessions.open_tab(second).expect("session");
                    // One of several tabs closes at once; only the last one asks.
                    v.close_tab(tab, cx);
                    assert!(v.terminals.sessions.tab(tab).is_none());
                    report
                        .borrow_mut()
                        .push((v.terminals.shown, text(cx) == before));

                    // Asking for a file goes back to the code and keeps the draft.
                    v.request_open_target(0, cx);
                    report
                        .borrow_mut()
                        .push((v.terminals.shown, text(cx) == before));

                    v.open_workspace(PathBuf::from("another-project"), cx);
                    report
                        .borrow_mut()
                        .push((v.terminals.sessions.len() == 2, text(cx) == before));
                });
            },
        );
    });
    assert_eq!(*seen.borrow(), [(true, true), (false, true), (true, true)]);
}

#[test]
fn find_steps_through_the_matches_and_replace_changes_only_the_selected_one() {
    let seen = Rc::new(RefCell::new(vec![]));
    let report = seen.clone();
    let mut fake = services(Mode::Auto, &[]);
    fake.load_first = Arc::new(|_| Ok(review_with("t")));
    open(fake, true, move |view, cx| {
        view.update(cx, |v, cx| v.open_target(0, cx));
        let view = view.clone();
        when(
            cx,
            "the file is open",
            {
                let seen = view.clone();
                move |cx: &mut App| {
                    let v = seen.read(cx);
                    opened(v)
                }
            },
            move |cx| {
                view.update(cx, |v, cx| {
                    let editor = v.editor.as_ref().expect("open file").editor.clone();
                    editor.update(cx, |e, cx| e.type_text("zzfoo zzbar ZZFOO\n", cx));
                    v.find.open = true;
                    v.find
                        .query
                        .update(cx, |input, cx| input.type_text("zzfoo", cx));
                    v.find
                        .with
                        .update(cx, |input, cx| input.type_text("new", cx));
                    let at = |cx: &App| editor.read(cx).selection();
                    let head =
                        |cx: &App| editor.read(cx).text().lines().next().unwrap().to_string();

                    v.find_step(false, cx);
                    report.borrow_mut().push((at(cx), head(cx)));
                    v.find_step(false, cx);
                    report.borrow_mut().push((at(cx), head(cx)));
                    v.find_step(true, cx);
                    report.borrow_mut().push((at(cx), head(cx)));
                    v.find_replace(cx);
                    report.borrow_mut().push((at(cx), head(cx)));
                });
            },
        );
    });
    let original = "zzfoo zzbar ZZFOO".to_string();
    assert_eq!(
        *seen.borrow(),
        [
            (0..5, original.clone()),
            (12..17, original.clone()),
            (0..5, original),
            (10..15, "new zzbar ZZFOO".to_string()),
        ]
    );
}

#[test]
fn coming_back_from_a_terminal_reports_a_changed_file_and_keeps_the_draft() {
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    let mut fake = services(Mode::Auto, &[]);
    fake.load_first = Arc::new(|_| Ok(review_with("t")));
    // The later reload finds what a program in the terminal wrote.
    fake.load = Arc::new(|_| {
        let mut review = review_with("t");
        review.source = "written by an agent".into();
        Ok(review)
    });
    open(fake, true, move |view, cx| {
        view.update(cx, |v, cx| v.open_target(0, cx));
        let view = view.clone();
        when(
            cx,
            "the file is open",
            {
                let seen = view.clone();
                move |cx: &mut App| {
                    let v = seen.read(cx);
                    opened(v)
                }
            },
            move |cx| {
                view.update(cx, |v, cx| {
                    let editor = v.editor.as_ref().expect("open file").editor.clone();
                    editor.update(cx, |e, cx| e.type_text("draft", cx));
                    v.add_terminal(cx);
                });
                let view = view.clone();
                // A step of its own: the edit is announced when the previous one ends.
                when(
                    cx,
                    "the edit is announced",
                    {
                        let seen = view.clone();
                        move |cx: &mut App| {
                            let v = seen.read(cx);
                            v.editor.is_some()
                        }
                    },
                    move |cx| {
                        view.update(cx, |v, cx| v.leave_terminal(cx));
                        let view = view.clone();
                        when(
                            cx,
                            "the file is read again",
                            {
                                let seen = view.clone();
                                move |cx: &mut App| {
                                    let v = seen.read(cx);
                                    v.session.review_outdated() && v.notice.is_some()
                                }
                            },
                            move |cx| {
                                let v = view.read(cx);
                                let editor = &v.editor.as_ref().expect("open file").editor;
                                *report.borrow_mut() = Some((
                                    editor.read(cx).text().contains("draft"),
                                    v.session.review_outdated(),
                                    v.notice.is_some(),
                                ));
                            },
                        );
                    },
                );
            },
        );
    });
    assert_eq!(*seen.borrow(), Some((true, true, true)));
}

#[test]
fn off_leaves_a_pure_lean_project_with_the_editor() {
    assert_eq!(
        observe(services(Mode::Off, &[]), false, state),
        (PanelLayout::Editor, false, 0)
    );
}

#[test]
fn off_keeps_the_linked_contracts_of_a_mixed_project() {
    assert_eq!(
        observe(services(Mode::Off, &[]), true, state),
        (PanelLayout::List(Category::Theorems), false, 0)
    );
}

#[test]
fn switching_off_and_back_clears_and_reloads_the_list() {
    let seen = Rc::new(RefCell::new(vec![]));
    let report = seen.clone();
    open(services(Mode::Auto, &[]), false, move |view, cx| {
        view.update(cx, |v, cx| v.set_extension_mode("lean", Mode::Off, cx));
        report.borrow_mut().push(state(view.read(cx)));
        view.update(cx, |v, cx| v.set_extension_mode("lean", Mode::Auto, cx));
        let (view, report) = (view.clone(), report.clone());
        when(
            cx,
            "the list is loaded again",
            {
                let seen = view.clone();
                move |cx: &mut App| {
                    let v = seen.read(cx);
                    !v.ext.saving && v.nav.catalog.visible.len() == 1
                }
            },
            move |cx| {
                report.borrow_mut().push(state(view.read(cx)));
            },
        );
    });
    assert_eq!(
        *seen.borrow(),
        vec![
            (PanelLayout::Editor, false, 0),
            (PanelLayout::List(Category::Theorems), true, 1)
        ]
    );
}

#[test]
fn on_adds_hand_picked_files_without_repeating_a_declaration_file() {
    let services = services(Mode::On, &["A.lean", "hidden/B.lean"]);
    assert_eq!(observe(services, false, |v| v.nav.catalog.visible.len()), 2);
}

#[test]
fn declaring_the_built_ins_changes_no_existing_row_and_lists_the_rest() {
    let natives = |id: &str, name: &str, category: &str| NativeInfo {
        id: id.into(),
        name: name.into(),
        category: category.into(),
        suffixes: Vec::new(),
    };
    let plain = services(Mode::Auto, &[]);
    let before = observe(plain, false, |v| v.extension_rows());
    let mut declared = services(Mode::Auto, &[]);
    declared.external.natives = vec![
        natives("vitest", "Vitest", "tests"),
        natives("lean", "Lean", "catalog"),
        natives("monochrome", "Monochrome", "palette"),
    ];
    let (after, lines) = observe(declared, false, |v| (v.extension_rows(), v.native_lines()));
    assert_eq!(before, after);
    assert!(after.iter().all(|r| r.permission.is_none()));
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].starts_with("Monochrome · "), "{lines:?}");

    // An installed program may already use one of these ids: it is never shown as ours.
    let mut taken = services(Mode::Auto, &[]);
    taken.external.natives = vec![natives("vitest", "Vitest", "tests")];
    taken.external.names = vec![("vitest".into(), "Third party".into())];
    let (rows, lines) = observe(taken, false, |v| (v.extension_rows(), v.native_lines()));
    assert!(rows.iter().any(|r| r.name == "Third party"), "{rows:?}");
    assert!(
        rows.iter()
            .all(|r| r.name != "Vitest" || r.permission.is_none())
    );
    assert_eq!(
        lines.len(),
        1,
        "the built-in one is still listed: {lines:?}"
    );
}

#[test]
fn settings_show_lean_with_its_detection_reason() {
    let rows = observe(services(Mode::Auto, &[]), false, |v| v.extension_rows());
    let lean = rows.iter().find(|r| r.id == "lean").expect("Lean row");
    assert_eq!(lean.name, "Lean");
    assert!(lean.reason.as_deref().is_some_and(|r| r.contains(".lean")));
    assert_eq!(lean.tool_missing, None);
}
