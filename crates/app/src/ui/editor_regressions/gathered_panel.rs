use super::*;
use pr00fview_core::{
    application::panel::Layout as PanelLayout,
    domain::panel::{Category, Declaration, Identity, Relation, Scope},
    ports::{
        extension::{Detection, Discovery, Inventory, Provider, ProviderError},
        files::FileReader,
    },
};

struct Fake {
    id: &'static str,
    category: Category,
    result: Result<Vec<Declaration>, String>,
    delay: u64,
}

impl Provider for Fake {
    fn id(&self) -> &str {
        self.id
    }
    fn category(&self) -> Category {
        self.category
    }
    fn detect(&self, _inventory: &Inventory) -> Result<Vec<Detection>, ProviderError> {
        Ok(vec![Detection {
            root: PathBuf::new(),
            reason: "test".into(),
            files: vec![],
        }])
    }
    fn discover(
        &self,
        _detection: &Detection,
        file: &Path,
        _reader: &dyn FileReader,
    ) -> Result<Discovery, ProviderError> {
        std::thread::sleep(Duration::from_millis(self.delay));
        match &self.result {
            Ok(found) => Ok(Discovery {
                declarations: found.iter().map(|d| place(d.clone(), file)).collect(),
                warnings: vec![],
            }),
            Err(message) => Err(ProviderError(message.clone())),
        }
    }
}

/// `gather` derives relations from paths and links, so the fake places each declaration
/// where the relation it was written with comes out the same for the open `file`.
fn place(mut d: Declaration, file: &Path) -> Declaration {
    let sibling = |name: String| file.with_file_name(name);
    let stem = file.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    match d.relation {
        Relation::DeclaredHere => d.identity.path = file.to_path_buf(),
        Relation::Explicit => {
            d.identity.path = sibling("linked-model.rs".into());
            d.links = vec![file.to_path_buf()];
        }
        Relation::Possible => d.identity.path = sibling(format!("{stem}.test.rs")),
        Relation::Unlinked => d.identity.path = PathBuf::from("elsewhere/unrelated.rs"),
    }
    d
}

fn found(id: &'static str, category: Category) -> Box<dyn Provider> {
    let declaration = Declaration {
        identity: Identity {
            provider: id.into(),
            root: PathBuf::new(),
            path: PathBuf::from("src/a.rs"),
            key: "k".into(),
        },
        label: "k".into(),
        line: 1,
        relation: Relation::DeclaredHere,
        links: vec![],
    };
    Box::new(Fake {
        id,
        category,
        result: Ok(vec![declaration]),
        delay: 0,
    })
}

fn failing(id: &'static str, category: Category) -> Box<dyn Provider> {
    Box::new(Fake {
        id,
        category,
        result: Err("cannot read".into()),
        delay: 0,
    })
}

fn with_providers(providers: Vec<Box<dyn Provider>>) -> Services {
    Services {
        providers: Arc::new(providers),
        ..services_with(
            Arc::new(|_| Ok(review_with("t"))),
            Arc::new(|_, _| Err("not under test".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        )
    }
}

#[test]
fn without_an_open_file_the_project_is_still_listed() {
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    gpui_platform::headless().run(move |cx| {
        let services = with_providers(vec![found("tests", Category::Tests)]);
        let view = cx.new(|cx| test_view(services, Path::new("demo"), vec![], cx));
        view.update(cx, |v, cx| {
            v.ext.pending = false;
            v.load_panel(cx);
        });
        let after = view.clone();
        once_gathered(cx, &view, 700, move |cx| {
            after.update(cx, |v, cx| {
                let in_file = v.rows(Category::Tests).len();
                v.choose_scope(Scope::Project, cx);
                let in_project = v.rows(Category::Tests).len();
                *report.borrow_mut() = Some((v.current_category(), in_file, in_project));
            });
        });
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    assert_eq!(*seen.borrow(), Some((Some(Category::Tests), 0, 1)));
}

/// Opens a file in a view, gathers, and reports the layout once the answer had time to land.
/// `meanwhile` runs right after `load_panel`, before any answer.
fn layout_after(
    providers: Vec<Box<dyn Provider>>,
    lean: bool,
    meanwhile: fn(&mut ReviewView),
) -> PanelLayout {
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("gathered-panel-workspace");
        let view = cx.new(|cx| test_view(with_providers(providers), &root, vec![], cx));
        view.update(cx, |v, cx| {
            v.nav.has_lean = lean;
            v.new_draft(root.join("src/a.rs"), cx);
            v.load_panel(cx);
            meanwhile(v);
        });
        let finished = view.clone();
        stop_after(cx, 400, move |cx| {
            *report.borrow_mut() = Some(finished.read(cx).panel_layout());
        });
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    seen.borrow_mut().take().expect("layout observed")
}

#[test]
fn a_failing_provider_keeps_its_tab_and_hides_nothing() {
    let layout = layout_after(
        vec![
            failing("vitest", Category::Tests),
            found("tla", Category::Properties),
        ],
        true,
        |_| {},
    );
    assert_eq!(
        layout,
        PanelLayout::Tabs(vec![
            Category::Tests,
            Category::Properties,
            Category::Theorems
        ])
    );
}

#[test]
fn declarations_and_lean_make_tests_and_theorems_tabs() {
    let layout = layout_after(vec![found("vitest", Category::Tests)], true, |_| {});
    assert_eq!(
        layout,
        PanelLayout::Tabs(vec![Category::Tests, Category::Theorems])
    );
}

#[test]
fn an_answer_after_the_epoch_changed_is_dropped() {
    let layout = layout_after(vec![found("vitest", Category::Tests)], false, |v| {
        v.session.begin_gather();
    });
    assert_eq!(layout, PanelLayout::Editor);
}

#[test]
fn an_answer_after_the_project_changed_is_dropped() {
    let layout = layout_after(vec![found("vitest", Category::Tests)], false, |v| {
        v.session.bump_workspace();
    });
    assert_eq!(layout, PanelLayout::Editor);
}

#[test]
fn without_providers_the_layout_is_the_lean_one() {
    assert_eq!(layout_after(vec![], false, |_| {}), PanelLayout::Editor);
    assert_eq!(
        layout_after(vec![], true, |_| {}),
        PanelLayout::List(Category::Theorems)
    );
}

pub(super) fn many(
    id: &'static str,
    category: Category,
    n: usize,
    delay: u64,
) -> Box<dyn Provider> {
    let declarations = (0..n)
        .map(|i| Declaration {
            identity: Identity {
                provider: id.into(),
                root: PathBuf::new(),
                path: PathBuf::from("src/a.rs"),
                key: format!("k{i}"),
            },
            label: format!("k{i}"),
            line: i + 1,
            relation: Relation::DeclaredHere,
            links: vec![],
        })
        .collect();
    Box::new(Fake {
        id,
        category,
        result: Ok(declarations),
        delay,
    })
}

/// Runs `step` after `ms` while the app keeps running.
pub(super) fn later(cx: &mut App, ms: u64, step: impl FnOnce(&mut App) + 'static) {
    let timer = cx.background_executor().timer(Duration::from_millis(ms));
    cx.spawn(async move |cx| {
        timer.await;
        cx.update(step);
    })
    .detach();
}

/// Runs `script` once the first gather has landed. Steps it schedules with `later` must land
/// before `quit - 500` ms more, when the app quits.
pub(super) fn once_gathered(
    cx: &mut App,
    view: &Entity<ReviewView>,
    quit: u64,
    script: impl FnOnce(&mut App) + 'static,
) {
    let watched = view.clone();
    let landed = move |cx: &mut App| watched.read(cx).ext.local_flint.is_some();
    when(cx, "the first gather lands", landed, move |cx| {
        script(cx);
        stop_after(cx, quit - 500, |_| {});
    });
}

/// Opens `src/a.rs` with a draft and gathers, then runs `script`.
fn scripted(
    providers: Vec<Box<dyn Provider>>,
    quit: u64,
    script: impl FnOnce(&Entity<ReviewView>, &mut App) + 'static,
) {
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("gathered-panel-workspace");
        let view = cx.new(|cx| test_view(with_providers(providers), &root, vec![], cx));
        view.update(cx, |v, cx| {
            v.new_draft(root.join("src/a.rs"), cx);
            v.load_panel(cx);
        });
        let scripted = view.clone();
        once_gathered(cx, &view, quit, move |cx| script(&scripted, cx));
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
}

#[test]
fn the_tab_label_names_the_category_and_its_own_count() {
    use super::super::panel::tab_label;
    assert_eq!(tab_label(Category::Tests, 3), "Tests 3");
    assert_eq!(
        tab_label(Category::Properties, 0),
        format!("{} 0", tr("Propiedades", "Properties"))
    );
    assert_eq!(
        tab_label(Category::Theorems, 12),
        format!("{} 12", tr("Teoremas", "Theorems"))
    );
}

#[test]
fn only_a_relation_from_another_file_has_a_badge() {
    use super::super::panel::relation_text;
    assert_eq!(relation_text(Relation::DeclaredHere), None);
    assert_eq!(relation_text(Relation::Unlinked), None);
    let explicit = relation_text(Relation::Explicit).expect("badge");
    let possible = relation_text(Relation::Possible).expect("badge");
    assert_ne!(explicit, possible);
    // The glyph alone tells them apart too.
    assert_ne!(explicit.chars().next(), possible.chars().next());
}

#[test]
fn the_notice_lists_failed_tools_and_not_partial_readings() {
    use super::super::panel::notice_line;
    use pr00fview_core::application::panel::{Failure, Gathered};
    let mut g = Gathered::default();
    assert_eq!(notice_line(&g), None);
    // A partial reading is not shown; a tool that failed is.
    g.warnings.push(("tla".into(), "dynamic case".into()));
    assert_eq!(notice_line(&g), None);
    g.failures.push(Failure {
        provider: "vitest".into(),
        message: "not installed".into(),
    });
    assert_eq!(notice_line(&g).as_deref(), Some("vitest: not installed"));
}

#[test]
fn the_tab_choice_survives_opening_another_file() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let report = seen.clone();
    scripted(
        vec![
            found("vitest", Category::Tests),
            found("tla", Category::Properties),
        ],
        1200,
        move |view, cx| {
            view.update(cx, |v, cx| {
                v.choose_tab(Category::Properties, cx);
                let root = v.root.clone().unwrap();
                v.open_document(None, root.join("src/b.rs"), None, cx);
            });
            let view = view.clone();
            when(
                cx,
                "the other file is gathered",
                {
                    let seen = view.clone();
                    move |cx: &mut App| {
                        let v = seen.read(cx);
                        v.editor
                            .as_ref()
                            .is_some_and(|d| d.path.ends_with("src/b.rs"))
                            && !v.gathered.categories().is_empty()
                    }
                },
                move |cx| {
                    let v = view.read(cx);
                    report.borrow_mut().push((
                        v.current_category(),
                        v.editor
                            .as_ref()
                            .is_some_and(|d| d.path.ends_with("src/b.rs")),
                    ));
                },
            );
        },
    );
    assert_eq!(*seen.borrow(), vec![(Some(Category::Properties), true)]);
}

#[test]
fn opening_another_file_drops_the_previous_declarations_until_the_new_answer() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let report = seen.clone();
    scripted(
        vec![many("vitest", Category::Tests, 2, 250)],
        1500,
        move |view, cx| {
            let landed = view.read(cx).gathered.categories();
            report.borrow_mut().push(landed);
            view.update(cx, |v, cx| {
                let root = v.root.clone().unwrap();
                v.open_document(None, root.join("src/b.rs"), None, cx);
            });
            let (early, late) = (view.clone(), view.clone());
            let (a, b) = (report.clone(), report.clone());
            when(
                cx,
                "the other file is open",
                {
                    let seen = view.clone();
                    move |cx: &mut App| {
                        let v = seen.read(cx);
                        v.editor
                            .as_ref()
                            .is_some_and(|d| d.path.ends_with("src/b.rs"))
                    }
                },
                move |cx| a.borrow_mut().push(early.read(cx).gathered.categories()),
            );
            when(
                cx,
                "the new answer lands",
                {
                    let seen = view.clone();
                    move |cx: &mut App| {
                        let v = seen.read(cx);
                        !v.gathered.categories().is_empty()
                    }
                },
                move |cx| b.borrow_mut().push(late.read(cx).gathered.categories()),
            );
        },
    );
    assert_eq!(
        *seen.borrow(),
        vec![vec![Category::Tests], vec![], vec![Category::Tests]]
    );
}

#[test]
fn choosing_a_tab_leaves_the_draft_alone() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let report = seen.clone();
    scripted(
        vec![
            found("vitest", Category::Tests),
            found("tla", Category::Properties),
        ],
        800,
        move |view, cx| {
            let draft = view.read(cx).editor.as_ref().unwrap().editor.clone();
            draft.update(cx, |e, cx| e.type_text("-- ", cx));
            let snapshot = |v: &ReviewView, cx: &App| {
                let editor = v.editor.as_ref().unwrap().editor.read(cx);
                (editor.text().to_string(), v.draft_modified(cx))
            };
            report.borrow_mut().push(snapshot(view.read(cx), cx));
            view.update(cx, |v, cx| v.choose_tab(Category::Properties, cx));
            report.borrow_mut().push(snapshot(view.read(cx), cx));
        },
    );
    let seen = seen.borrow();
    assert!(seen[0].1 && seen[0].0.starts_with("-- "));
    assert_eq!(seen[0], seen[1]);
}

#[test]
fn the_selected_row_is_kept_per_tab() {
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    scripted(
        vec![
            many("vitest", Category::Tests, 3, 0),
            many("tla", Category::Properties, 3, 0),
        ],
        800,
        move |view, cx| {
            view.update(cx, |v, cx| {
                v.choose_tab(Category::Tests, cx);
                v.pick_row(Category::Tests, 2, cx);
                v.choose_tab(Category::Properties, cx);
                v.pick_row(Category::Properties, 1, cx);
                v.choose_tab(Category::Tests, cx);
            });
            let v = view.read(cx);
            *report.borrow_mut() = Some((
                v.panel.selected(Category::Tests),
                v.panel.selected(Category::Properties),
                v.current_category(),
            ));
        },
    );
    assert_eq!(
        seen.borrow_mut().take(),
        Some((2, 1, Some(Category::Tests)))
    );
}

#[test]
fn on_a_provider_tab_the_arrows_move_its_rows_and_the_lean_actions_are_off() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let report = seen.clone();
    scripted(
        vec![many("vitest", Category::Tests, 3, 0)],
        800,
        move |view, cx| {
            view.update(cx, |v, cx| {
                v.nav.has_lean = true;
                v.choose_tab(Category::Tests, cx);
            });
            report
                .borrow_mut()
                .push((view.read(cx).lean_actions_on(), 0));
            for step in [1, 1, 1, -1] {
                view.update(cx, |v, cx| v.step_provider_row(step, cx));
                let v = view.read(cx);
                report
                    .borrow_mut()
                    .push((v.lean_actions_on(), v.panel.selected(Category::Tests)));
            }
            view.update(cx, |v, cx| v.choose_tab(Category::Theorems, cx));
            report
                .borrow_mut()
                .push((view.read(cx).lean_actions_on(), 0));
        },
    );
    // Clamped at the last row; Lean actions return with the Theorems tab.
    assert_eq!(
        *seen.borrow(),
        [
            (false, 0),
            (false, 1),
            (false, 2),
            (false, 2),
            (false, 1),
            (true, 0)
        ]
    );
}

#[test]
fn the_provider_footer_counts_its_declarations_and_the_lean_one_stays_separate() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let report = seen.clone();
    scripted(
        vec![many("vitest", Category::Tests, 3, 0)],
        800,
        move |view, cx| {
            view.update(cx, |v, _| v.nav.has_lean = true);
            let v = view.read(cx);
            report.borrow_mut().push((
                v.tab_count(Category::Tests),
                v.provider_tab(),
                v.tab_count(Category::Theorems),
            ));
            view.update(cx, |v, cx| v.choose_tab(Category::Theorems, cx));
            report
                .borrow_mut()
                .push((0, view.read(cx).provider_tab(), 0));
        },
    );
    assert_eq!(
        *seen.borrow(),
        vec![(3, Some(Category::Tests), 0), (0, None, 0)]
    );
}

fn labeled(id: &'static str, category: Category, rows: &[(&str, Relation)]) -> Box<dyn Provider> {
    let declarations = rows
        .iter()
        .enumerate()
        .map(|(i, (label, relation))| Declaration {
            identity: Identity {
                provider: id.into(),
                root: PathBuf::new(),
                path: PathBuf::from("src/b.rs"),
                key: format!("{label}{i}"),
            },
            label: (*label).into(),
            line: i + 1,
            relation: *relation,
            links: vec![],
        })
        .collect();
    Box::new(Fake {
        id,
        category,
        result: Ok(declarations),
        delay: 0,
    })
}

pub(super) fn type_in_search(view: &Entity<ReviewView>, text: &str, cx: &mut App) {
    let input = view
        .read(cx)
        .nav
        .field(super::super::Field::Theorems)
        .clone();
    input.update(cx, |e, cx| e.type_text(text, cx));
}

fn shown(view: &Entity<ReviewView>, cx: &App) -> String {
    let v = view.read(cx);
    v.nav
        .field(super::super::Field::Theorems)
        .read(cx)
        .text()
        .to_string()
}

pub(super) fn labels(v: &ReviewView, category: Category) -> Vec<String> {
    v.rows(category).iter().map(|d| d.label.clone()).collect()
}

pub(super) type Step = Box<dyn FnOnce(&Entity<ReviewView>, &mut App)>;

/// Runs one step per app update, so the input's change events land between steps.
pub(super) fn steps(cx: &mut App, view: &Entity<ReviewView>, list: Vec<Step>) {
    let view = view.clone();
    cx.spawn(async move |cx| {
        for step in list {
            until(cx, "the step before is delivered", |_| true).await;
            cx.update(|cx| step(&view, cx));
        }
    })
    .detach();
}

pub(super) fn tab(category: Category) -> Step {
    Box::new(move |view, cx| view.update(cx, |v, cx| v.choose_tab(category, cx)))
}

pub(super) fn typing(text: &'static str) -> Step {
    Box::new(move |view, cx| type_in_search(view, text, cx))
}

#[test]
fn each_tab_keeps_its_own_search_text_and_filters_only_its_rows() {
    type Seen = (String, String, String, String, Option<Vec<String>>);
    let seen: Rc<RefCell<Vec<Seen>>> = Rc::default();
    let tests = [
        ("alpha", Relation::DeclaredHere),
        ("Beta", Relation::DeclaredHere),
    ];
    let providers = vec![
        labeled("vitest", Category::Tests, &tests),
        labeled(
            "tla",
            Category::Properties,
            &[("x1", Relation::DeclaredHere)],
        ),
    ];
    let report = seen.clone();
    scripted(providers, 1500, move |view, cx| {
        let note = |report: Rc<RefCell<Vec<Seen>>>| -> Step {
            Box::new(move |view, cx| {
                let v = view.read(cx);
                report.borrow_mut().push((
                    shown(view, cx),
                    v.panel.query(Category::Tests).to_string(),
                    v.panel.query(Category::Properties).to_string(),
                    v.nav.theorem_query.clone(),
                    v.provider_tab().map(|c| labels(v, c)),
                ));
            })
        };
        view.update(cx, |v, _| v.nav.has_lean = true);
        steps(
            cx,
            view,
            vec![
                tab(Category::Tests),
                typing("BE"),
                note(report.clone()),
                tab(Category::Properties),
                note(report.clone()),
                typing("y"),
                tab(Category::Theorems),
                typing("Zz"),
                note(report.clone()),
                tab(Category::Tests),
                note(report.clone()),
                tab(Category::Theorems),
                note(report),
            ],
        );
    });
    let row = |a: &str, b: &str, c: &str, d: &str, e: Option<&[&str]>| -> Seen {
        (
            a.into(),
            b.into(),
            c.into(),
            d.into(),
            e.map(|l| l.iter().map(|s| s.to_string()).collect()),
        )
    };
    assert_eq!(
        *seen.borrow(),
        vec![
            row("BE", "BE", "", "", Some(&["Beta"])),
            row("", "BE", "", "", Some(&["x1"])),
            row("Zz", "BE", "y", "zz", None),
            row("BE", "BE", "y", "zz", Some(&["Beta"])),
            row("Zz", "BE", "y", "zz", None),
        ]
    );
}

#[test]
fn the_filter_also_matches_the_provider_id_and_keeps_the_selection_on_visible_rows() {
    let seen: Rc<RefCell<Vec<usize>>> = Rc::default();
    let providers = vec![labeled(
        "vitest",
        Category::Tests,
        &[("a", Relation::DeclaredHere), ("b", Relation::DeclaredHere)],
    )];
    let report = seen.clone();
    scripted(providers, 1200, move |view, cx| {
        let (r1, r2, r3) = (report.clone(), report.clone(), report);
        steps(
            cx,
            view,
            vec![
                typing("VITE"),
                Box::new(move |view, cx| {
                    r1.borrow_mut()
                        .push(view.read(cx).rows(Category::Tests).len());
                    view.update(cx, |v, cx| v.step_provider_row(1, cx));
                }),
                Box::new(move |view, cx| {
                    r2.borrow_mut()
                        .push(view.read(cx).selected_row(Category::Tests));
                    view.update(cx, |v, _| v.panel.select(Category::Tests, 1));
                }),
                typing("zz"),
                Box::new(move |view, cx| {
                    let v = view.read(cx);
                    r3.borrow_mut().push(v.rows(Category::Tests).len());
                    r3.borrow_mut().push(v.selected_row(Category::Tests));
                }),
            ],
        );
    });
    assert_eq!(*seen.borrow(), vec![2, 1, 0, 0]);
}

#[test]
fn the_scope_changes_the_counts_and_clamps_the_selection() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let report = seen.clone();
    scripted(
        vec![labeled(
            "vitest",
            Category::Tests,
            &[
                ("a", Relation::DeclaredHere),
                ("b", Relation::Unlinked),
                ("c", Relation::Unlinked),
            ],
        )],
        800,
        move |view, cx| {
            report
                .borrow_mut()
                .push((view.read(cx).tab_count(Category::Tests), 0));
            view.update(cx, |v, cx| v.choose_scope(Scope::Project, cx));
            view.update(cx, |v, _| v.panel.select(Category::Tests, 2));
            let v = view.read(cx);
            report.borrow_mut().push((
                v.tab_count(Category::Tests),
                v.selected_row(Category::Tests),
            ));
            view.update(cx, |v, cx| v.choose_scope(Scope::File, cx));
            let v = view.read(cx);
            report.borrow_mut().push((
                v.tab_count(Category::Tests),
                v.selected_row(Category::Tests),
            ));
        },
    );
    assert_eq!(*seen.borrow(), vec![(1, 0), (3, 2), (1, 0)]);
}

#[test]
fn an_empty_file_scope_offers_the_project_and_the_button_switches_to_it() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let report = seen.clone();
    scripted(
        vec![labeled(
            "vitest",
            Category::Tests,
            &[("a", Relation::Unlinked), ("b", Relation::Unlinked)],
        )],
        800,
        move |view, cx| {
            let v = view.read(cx);
            report.borrow_mut().push((
                v.offers_project(Category::Tests),
                v.rows(Category::Tests).len(),
            ));
            view.update(cx, |v, cx| v.choose_scope(Scope::Project, cx));
            let v = view.read(cx);
            report.borrow_mut().push((
                v.offers_project(Category::Tests),
                v.rows(Category::Tests).len(),
            ));
        },
    );
    assert_eq!(*seen.borrow(), vec![(true, 0), (false, 2)]);
}

#[test]
fn enter_opens_the_selected_filtered_row_without_changing_tab_or_scope() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let report = seen.clone();
    let providers = vec![labeled(
        "vitest",
        Category::Tests,
        &[("one", Relation::Possible), ("two", Relation::Possible)],
    )];
    scripted(providers, 1500, move |view, cx| {
        steps(
            cx,
            view,
            vec![
                typing("two"),
                Box::new(|view, cx| view.update(cx, |v, cx| v.open_selected_row(cx))),
                Box::new(move |view, cx| {
                    let v = view.read(cx);
                    report.borrow_mut().push((
                        v.editor
                            .as_ref()
                            .is_some_and(|d| d.path.ends_with("src/a.test.rs")),
                        v.current_category(),
                        v.panel.scope(),
                        v.panel.query(Category::Tests).to_string(),
                    ));
                }),
            ],
        );
    });
    assert_eq!(
        *seen.borrow(),
        vec![(true, Some(Category::Tests), Scope::File, "two".into())]
    );
}

#[test]
fn the_scope_and_each_tab_query_survive_opening_another_file() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let report = seen.clone();
    let providers = vec![
        labeled("vitest", Category::Tests, &[("k1", Relation::Unlinked)]),
        labeled(
            "tla",
            Category::Properties,
            &[("p1", Relation::DeclaredHere)],
        ),
    ];
    scripted(providers, 2000, move |view, cx| {
        steps(
            cx,
            view,
            vec![
                Box::new(|view, cx| view.update(cx, |v, cx| v.choose_scope(Scope::Project, cx))),
                tab(Category::Properties),
                typing("p"),
                tab(Category::Tests),
                typing("k"),
                Box::new(|view, cx| {
                    view.update(cx, |v, cx| {
                        let root = v.root.clone().unwrap();
                        v.open_document(None, root.join("src/b.rs"), None, cx);
                    })
                }),
                Box::new(|_, _| {}),
                Box::new(|_, _| {}),
                Box::new(|_, _| {}),
                Box::new(|_, _| {}),
                Box::new(|_, _| {}),
                Box::new(|_, _| {}),
                Box::new(move |view, cx| {
                    let text = shown(view, cx);
                    let v = view.read(cx);
                    report.borrow_mut().push((
                        v.panel.scope(),
                        v.panel.query(Category::Properties).to_string(),
                        v.panel.query(Category::Tests).to_string(),
                        text,
                        v.rows(Category::Tests).len(),
                    ));
                }),
            ],
        );
    });
    assert_eq!(
        *seen.borrow(),
        vec![(Scope::Project, "p".into(), "k".into(), "k".into(), 1)]
    );
}

// ── Settings → Extensions ──────────────────────────────────────────────────────────
use super::super::extensions::integration_rows;
use pr00fview_core::domain::panel::Mode;

type SaveLog = Arc<std::sync::Mutex<Vec<(String, Mode, Vec<PathBuf>)>>>;

thread_local! {
    /// What `save_prefs` received in the test running on this thread.
    static SAVES: SaveLog = Arc::default();
}

fn prefs_services(providers: Vec<Box<dyn Provider>>, prefs: Prefs, fail_save: bool) -> Services {
    let log = SAVES.with(|s| s.clone());
    Services {
        load_prefs: Arc::new(move |_| (prefs.clone(), vec![])),
        activation: None,
        updates: None,
        save_prefs: Arc::new(move |_, id, mode, manual| {
            log.lock()
                .unwrap()
                .push((id.to_owned(), mode, manual.to_vec()));
            if fail_save {
                Err(io::Error::other("disk full"))
            } else {
                Ok(())
            }
        }),
        tool_status: Arc::new(|_, id| Some(format!("local {id} not found"))),
        ..with_providers(providers)
    }
}

/// Opens `src/a.rs` like a workspace does (prefs first), then runs `script` at 500 ms.
fn drive(
    services: Services,
    lean: bool,
    quit: u64,
    script: impl FnOnce(&Entity<ReviewView>, &mut App) + 'static,
) {
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("gathered-panel-workspace");
        let view = cx.new(|cx| test_view(services, &root, vec![], cx));
        view.update(cx, |v, cx| {
            v.nav.has_lean = lean;
            v.load_extension_prefs(cx);
            v.new_draft(root.join("src/a.rs"), cx);
            v.load_panel(cx);
        });
        let scripted = view.clone();
        once_gathered(cx, &view, quit, move |cx| script(&scripted, cx));
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
}

fn off() -> Prefs {
    Prefs::from([("vitest".to_string(), (Mode::Off, vec![]))])
}

fn observe<T: 'static>(
    services: Services,
    lean: bool,
    read: impl Fn(&ReviewView) -> T + 'static,
) -> T {
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    drive(services, lean, 700, move |view, cx| {
        *report.borrow_mut() = Some(read(view.read(cx)));
    });
    seen.borrow_mut().take().expect("observed")
}

fn vitest() -> Vec<Box<dyn Provider>> {
    vec![found("vitest", Category::Tests)]
}

fn saves() -> Vec<(String, Mode, Vec<PathBuf>)> {
    SAVES.with(|s| s.lock().unwrap().clone())
}

#[test]
fn a_stored_off_removes_the_tab_and_the_layout_returns_to_lean() {
    let on = observe(prefs_services(vitest(), Prefs::new(), false), true, |v| {
        v.panel_layout()
    });
    let disabled = observe(prefs_services(vitest(), off(), false), true, |v| {
        v.panel_layout()
    });
    assert_eq!(
        on,
        PanelLayout::Tabs(vec![Category::Tests, Category::Theorems])
    );
    assert_eq!(disabled, PanelLayout::List(Category::Theorems));
}

#[test]
fn switching_off_then_auto_takes_the_tab_away_and_brings_it_back() {
    let seen = Rc::new(RefCell::new(vec![]));
    let report = seen.clone();
    drive(
        prefs_services(vitest(), Prefs::new(), false),
        false,
        1800,
        move |view, cx| {
            report.borrow_mut().push(view.read(cx).panel_layout());
            view.update(cx, |v, cx| v.set_extension_mode("vitest", Mode::Off, cx));
            let (view, report) = (view.clone(), report.clone());
            when(
                cx,
                "the tab is gone",
                {
                    let seen = view.clone();
                    move |cx: &mut App| {
                        let v = seen.read(cx);
                        !v.ext.saving && v.panel_layout() == PanelLayout::Editor
                    }
                },
                move |cx| {
                    report.borrow_mut().push(view.read(cx).panel_layout());
                    view.update(cx, |v, cx| v.set_extension_mode("vitest", Mode::Auto, cx));
                    when(
                        cx,
                        "the tab is back",
                        {
                            let seen = view.clone();
                            move |cx: &mut App| {
                                let v = seen.read(cx);
                                !v.ext.saving
                                    && v.panel_layout() == PanelLayout::List(Category::Tests)
                            }
                        },
                        move |cx| {
                            report.borrow_mut().push(view.read(cx).panel_layout());
                        },
                    );
                },
            );
        },
    );
    assert_eq!(
        *seen.borrow(),
        vec![
            PanelLayout::List(Category::Tests),
            PanelLayout::Editor,
            PanelLayout::List(Category::Tests)
        ]
    );
    assert_eq!(
        saves(),
        vec![
            ("vitest".into(), Mode::Off, vec![]),
            ("vitest".into(), Mode::Auto, vec![])
        ]
    );
}

#[test]
fn a_manual_file_is_saved_with_the_mode_and_can_be_removed() {
    drive(
        prefs_services(vitest(), Prefs::new(), false),
        false,
        1500,
        |view, cx| {
            view.update(cx, |v, cx| {
                v.set_extension_mode("vitest", Mode::On, cx);
                v.use_open_file("vitest", cx);
            });
            let view = view.clone();
            when(
                cx,
                "the manual file is saved",
                {
                    let seen = view.clone();
                    move |cx: &mut App| {
                        let v = seen.read(cx);
                        !v.ext.saving && !saves().is_empty()
                    }
                },
                move |cx| {
                    view.update(cx, |v, cx| v.drop_manual_file("vitest", 0, cx));
                },
            );
        },
    );
    let manual = vec![PathBuf::from("src/a.rs")];
    let last = saves().last().cloned();
    assert!(saves().contains(&("vitest".into(), Mode::On, manual)));
    assert_eq!(last, Some(("vitest".into(), Mode::On, vec![])));
}

#[test]
fn a_failing_save_keeps_the_choice_and_shows_a_notice() {
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    drive(
        prefs_services(vitest(), Prefs::new(), true),
        false,
        1200,
        move |view, cx| {
            view.update(cx, |v, cx| v.set_extension_mode("vitest", Mode::Off, cx));
            let view = view.clone();
            when(
                cx,
                "the failed save is reported",
                {
                    let seen = view.clone();
                    move |cx: &mut App| {
                        let v = seen.read(cx);
                        !v.ext.saving && v.notice.is_some()
                    }
                },
                move |cx| {
                    let v = view.read(cx);
                    *report.borrow_mut() = Some((v.ext.settings["vitest"].0, v.notice.clone()));
                },
            );
        },
    );
    let (mode, notice) = seen.borrow_mut().take().expect("observed");
    assert_eq!(mode, Mode::Off);
    assert!(notice.unwrap().contains("disk full"));
}

#[test]
fn an_answer_from_before_a_mode_change_is_dropped() {
    let slow: Vec<Box<dyn Provider>> = vec![many("vitest", Category::Tests, 1, 300)];
    let layout = observe(prefs_services(slow, Prefs::new(), false), false, |v| {
        v.panel_layout()
    });
    // The slow gather started before the change below; its late answer must not win.
    assert_eq!(layout, PanelLayout::List(Category::Tests));
    let slow: Vec<Box<dyn Provider>> = vec![many("vitest", Category::Tests, 1, 600)];
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    drive(
        prefs_services(slow, Prefs::new(), false),
        false,
        1800,
        move |view, cx| {
            view.update(cx, |v, cx| {
                v.load_panel(cx);
                v.set_extension_mode("vitest", Mode::Off, cx);
            });
            let view = view.clone();
            later(cx, 900, move |cx| {
                *report.borrow_mut() = Some(view.read(cx).panel_layout());
            });
        },
    );
    assert_eq!(seen.borrow_mut().take(), Some(PanelLayout::Editor));
}

#[test]
fn auto_without_detections_shows_no_tab() {
    /// Detects nothing: Auto must add no tab.
    struct NoSignals;
    impl Provider for NoSignals {
        fn id(&self) -> &str {
            "vitest"
        }
        fn category(&self) -> Category {
            Category::Tests
        }
        fn detect(&self, _: &Inventory) -> Result<Vec<Detection>, ProviderError> {
            Ok(vec![])
        }
        fn discover(
            &self,
            _: &Detection,
            _: &Path,
            _: &dyn FileReader,
        ) -> Result<Discovery, ProviderError> {
            unreachable!("nothing was detected")
        }
    }
    let none: Vec<Box<dyn Provider>> = vec![Box::new(NoSignals)];
    let layout = observe(prefs_services(none, Prefs::new(), false), false, |v| {
        v.panel_layout()
    });
    assert_eq!(layout, PanelLayout::Editor);
}

#[test]
fn a_test_extension_left_unset_is_on() {
    let mode = observe(prefs_services(vitest(), Prefs::new(), false), false, |v| {
        v.ext.settings.get("vitest").map(|p| p.0)
    });
    assert_eq!(mode, Some(Mode::On));
}

#[test]
fn the_rows_show_the_detection_reason_and_the_missing_tool() {
    let rows = observe(prefs_services(vitest(), Prefs::new(), false), false, |v| {
        integration_rows(
            &["vitest".to_string()],
            &v.ext.settings,
            &v.ext.detections,
            &v.ext.tools,
        )
    });
    assert_eq!(rows[0].reason.as_deref(), Some("test"));
    assert_eq!(
        rows[0].tool_missing.as_deref(),
        Some("local vitest not found")
    );
}

#[test]
fn the_extensions_section_is_offered_with_a_workspace_open() {
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    drive(
        prefs_services(vitest(), Prefs::new(), false),
        false,
        700,
        move |view, cx| {
            *report.borrow_mut() =
                Some(view.update(cx, |v, _| !v.listed_extensions("").is_empty()));
        },
    );
    assert_eq!(seen.borrow_mut().take(), Some(true));
}
