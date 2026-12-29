use super::super::extensions::integration_rows;
use super::super::panel::notice_line;
use super::gathered_panel::{labels, later, steps, tab, typing};
use super::*;
use crate::t2_support::Example;
use pr00fview_core::{
    application::panel::Layout as PanelLayout,
    domain::panel::{Category, Mode, Relation, Scope},
};

/// Opens the example like a workspace does (preferences first, then the file) and runs
/// `script` once everything had time to land. `quit` bounds the run.
fn open_example(
    example: &Example,
    file: &'static str,
    quit: u64,
    script: impl FnOnce(&Entity<ReviewView>, &mut App) + 'static,
) {
    let services = example.services(services_with(
        Arc::new(|_| Err(io::Error::other("no Rust target in this example"))),
        Arc::new(|_, _| Err("not under test".into())),
        Arc::new(|_, _, _| Ok(())),
        Arc::new(|_, _| Ok(())),
    ));
    let (root, files) = (example.root(), example.files());
    gpui_platform::headless().run(move |cx| {
        let view = cx.new(|cx| test_view(services, &root, vec![], cx));
        view.update(cx, |v, cx| {
            v.nav.files = Arc::new(files);
            v.load_extension_prefs(cx);
            v.open_document(None, root.join(file), None, cx);
        });
        let scripted = view.clone();
        let watched = view.clone();
        let loaded = move |cx: &mut App| {
            let v = watched.read(cx);
            opened(v) && !v.ext.pending && v.ext.local_flint.is_some()
        };
        when(cx, "the example is open and gathered", loaded, move |cx| {
            script(&scripted, cx);
            stop_after(cx, quit - 600, |_| {});
        });
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
}

fn observe<T: 'static>(
    example: &Example,
    read: impl FnOnce(&Entity<ReviewView>, &mut App) -> T + 'static,
) -> T {
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    open_example(example, "src/counter.ts", 1200, move |view, cx| {
        *report.borrow_mut() = Some(read(view, cx));
    });
    seen.borrow_mut().take().expect("observed")
}

/// What the panel shows for the open file under the current scope.
#[derive(Debug, PartialEq)]
struct Shown {
    layout: PanelLayout,
    tests: Vec<String>,
    properties: Vec<String>,
    counts: (usize, usize),
}

fn shown(v: &ReviewView) -> Shown {
    Shown {
        layout: v.panel_layout(),
        tests: labels(v, Category::Tests),
        properties: labels(v, Category::Properties),
        counts: (
            v.tab_count(Category::Tests),
            v.tab_count(Category::Properties),
        ),
    }
}

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

fn notice(v: &ReviewView) -> String {
    let partial = v.gathered.warnings.iter();
    partial
        .map(|(provider, warning)| format!("{provider}: {warning}"))
        .chain(notice_line(&v.gathered))
        .collect::<Vec<_>>()
        .join(" · ")
}

const TESTS_AND_PROPERTIES: fn() -> PanelLayout =
    || PanelLayout::Tabs(vec![Category::Tests, Category::Properties]);

/// Criterion: the example opens without Node installed (no `node_modules`) with a Tests and
/// a Properties tab and no Theorems tab (no Lean here). The counts follow the scope.
#[test]
fn the_example_opens_with_tests_and_properties_and_counts_follow_the_scope() {
    let example = Example::new();
    assert!(!example.root().join("node_modules").exists());
    let (file, relation, project) = observe(&example, |view, cx| {
        view.update(cx, |v, _| {
            let file = shown(v);
            let relation = v.rows(Category::Properties)[0].relation;
            v.panel.set_scope(Scope::Project);
            (file, relation, shown(v))
        })
    });
    assert_eq!(
        file,
        Shown {
            layout: TESTS_AND_PROPERTIES(),
            tests: strings(&["incrementa de 0 a 1", "omitido", "pendiente"]),
            properties: strings(&["small · count < 3"]),
            counts: (3, 1),
        }
    );
    assert_eq!(relation, Relation::Possible);
    assert_eq!(
        project,
        Shown {
            layout: TESTS_AND_PROPERTIES(),
            tests: strings(&[
                "incrementa de 0 a 1",
                "omitido",
                "pendiente",
                "igual",
                "igual"
            ]),
            properties: strings(&[
                "small · count < 3",
                "small · count <= 3",
                "small · count < 3",
                "positive · count >= 0",
                "tiny · count < 1",
                "ok · n >= 0"
            ]),
            counts: (5, 6),
        }
    );
}

/// Dynamic names and unsupported syntax are partial readings: the providers report them,
/// with no invented rows for them.
#[test]
fn dynamic_cases_and_unreadable_syntax_are_partial_readings_without_invented_rows() {
    let example = Example::new();
    let (file, project) = observe(&example, |view, cx| {
        view.update(cx, |v, _| {
            let file = (notice(v), shown(v));
            v.panel.set_scope(Scope::Project);
            (file, (notice(v), shown(v)))
        })
    });
    for (line, rows) in [file, project] {
        assert!(
            line.contains("vitest: src/dup.test.ts:4 dynamic case name not read"),
            "{line}"
        );
        assert!(
            line.contains("tla-ts: src/bad.tla.ts:1 property not read"),
            "{line}"
        );
        assert!(
            !rows.tests.iter().any(|t| t.contains("dinamico")),
            "{:?}",
            rows.tests
        );
        assert!(!rows.properties.iter().any(|t| t.contains('x')));
    }
}

/// Each tab filters only its own rows; the search also works over the project.
#[test]
fn search_filters_the_rows_of_each_tab_on_its_own() {
    let example = Example::new();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let report = seen.clone();
    open_example(&example, "src/counter.ts", 2000, move |view, cx| {
        view.update(cx, |v, cx| v.choose_scope(Scope::Project, cx));
        let at = |view: &Entity<ReviewView>, cx: &mut App| {
            let v = view.read(cx);
            (labels(v, Category::Tests), labels(v, Category::Properties))
        };
        let (a, b, c) = (report.clone(), report.clone(), report);
        steps(
            cx,
            view,
            vec![
                typing("pend"),
                Box::new(move |view, cx| a.borrow_mut().push(at(view, cx))),
                tab(Category::Properties),
                typing("tiny"),
                Box::new(move |view, cx| b.borrow_mut().push(at(view, cx))),
                tab(Category::Tests),
                Box::new(move |view, cx| c.borrow_mut().push(at(view, cx))),
            ],
        );
    });
    assert_eq!(
        *seen.borrow(),
        vec![
            (
                strings(&["pendiente"]),
                strings(&[
                    "small · count < 3",
                    "small · count <= 3",
                    "small · count < 3",
                    "positive · count >= 0",
                    "tiny · count < 1",
                    "ok · n >= 0"
                ])
            ),
            (strings(&["pendiente"]), strings(&["tiny · count < 1"])),
            (strings(&["pendiente"]), strings(&["tiny · count < 1"])),
        ]
    );
}

/// Picking a row opens its file at its line when the draft is clean (the editor is checked
/// the way a user would: the line the cursor selected is the one a typed marker replaces).
#[test]
fn choosing_a_row_opens_its_file_at_its_line() {
    let example = Example::new();
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    open_example(&example, "src/counter.ts", 2000, move |view, cx| {
        view.update(cx, |v, cx| {
            v.choose_scope(Scope::Project, cx);
            v.pick_row(Category::Tests, 4, cx);
        });
        let view = view.clone();
        when(
            cx,
            "the row's file is open",
            {
                let seen = view.clone();
                move |cx: &mut App| {
                    let v = seen.read(cx);
                    v.editor
                        .as_ref()
                        .is_some_and(|d| d.path.ends_with("src/dup.test.ts"))
                }
            },
            move |cx| {
                let v = view.read(cx);
                let draft = v.editor.as_ref().expect("a file is open");
                let (path, before) = (draft.path.clone(), draft.editor.read(cx).text().to_owned());
                let editor = draft.editor.clone();
                editor.update(cx, |e, cx| e.type_text("@@", cx));
                let after = editor.read(cx).text().to_owned();
                *report.borrow_mut() =
                    Some((path, before, after.lines().position(|l| l.contains("@@"))));
            },
        );
    });
    let (path, before, marked) = seen.borrow_mut().take().expect("observed");
    assert_eq!(path, example.root().join("src/dup.test.ts"));
    assert!(before.starts_with("import { expect, it } from 'vitest'"));
    // The last «igual» is declared on line 3, so the marker lands on index 2.
    assert_eq!(marked, Some(2));
}

/// With a modified draft the row asks first: the draft, its file and the disk stay as they were.
#[test]
fn choosing_a_row_of_the_open_file_keeps_the_draft_without_asking() {
    let example = Example::new();
    let before = example.read("src/counter.ts");
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    open_example(&example, "src/counter.ts", 2000, move |view, cx| {
        let editor = view.read(cx).editor.as_ref().unwrap().editor.clone();
        editor.update(cx, |e, cx| e.type_text("// draft\n", cx));
        view.update(cx, |v, cx| {
            v.choose_scope(Scope::Project, cx);
            v.pick_row(Category::Tests, 3, cx);
        });
        let view = view.clone();
        later(cx, 400, move |cx| {
            let v = view.read(cx);
            let draft = v.editor.as_ref().unwrap();
            *report.borrow_mut() = Some((
                draft.path.clone(),
                draft.editor.read(cx).text().to_owned(),
                draft.editor.read(cx).modified(),
                v.discard.is_some(),
            ));
        });
    });
    let (path, text, modified, asking) = seen.borrow_mut().take().expect("observed");
    assert_eq!(path, example.root().join("src/counter.ts"));
    assert_eq!(text, format!("// draft\n{before}"));
    assert!(modified && !asking);
    assert_eq!(example.read("src/counter.ts"), before);
}

/// The tool-missing line of both integrations is the real local-tool check (never PATH,
/// never a process). There is nothing else to observe about processes: no code path of this
/// scenario has one to start, so this asserts the row text only.
#[test]
fn the_rows_say_which_local_tool_is_missing() {
    let example = Example::new();
    let rows = observe(&example, |view, cx| {
        let v = view.read(cx);
        integration_rows(
            &["vitest".to_string(), "tla-ts".to_string()],
            &v.ext.settings,
            &v.ext.detections,
            &v.ext.tools,
        )
    });
    let root = example.root();
    for (row, tool) in rows.iter().zip(["vitest", "tla"]) {
        let id = row.id.as_str();
        let expected = crate::tool_status(&root, id).expect("no local tool in the example");
        assert_eq!(row.tool_missing.as_deref(), Some(expected.as_str()));
        assert!(expected.contains(&format!("node_modules/.bin/{tool}")));
        // Test extensions are on unless switched off; the rest stay automatic.
        let default = if id == "vitest" { Mode::On } else { Mode::Auto };
        assert_eq!(row.mode, default);
    }
    assert_eq!(
        rows[0].reason.as_deref(),
        Some("vitest in package.json devDependencies")
    );
    assert!(
        rows[1]
            .reason
            .as_deref()
            .unwrap()
            .ends_with("(separate model)")
    );
}

fn after_a_mode_change(example: &Example, mode: Mode) -> (Shown, Option<(Mode, Vec<PathBuf>)>) {
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    open_example(example, "src/counter.ts", 1800, move |view, cx| {
        view.update(cx, |v, cx| v.set_extension_mode("vitest", mode, cx));
        let view = view.clone();
        when(
            cx,
            "the mode change is saved and shown",
            {
                let seen = view.clone();
                move |cx: &mut App| {
                    let v = seen.read(cx);
                    !v.ext.saving && shown(v).tests.is_empty() == (mode == Mode::Off)
                }
            },
            move |cx| {
                let v = view.read(cx);
                *report.borrow_mut() = Some((shown(v), v.ext.settings.get("vitest").cloned()));
            },
        );
    });
    seen.borrow_mut().take().expect("observed")
}

/// Switching Vitest off leaves only Properties, stores the choice in the (temporary)
/// configuration directory and a new workspace over it starts with Vitest off.
#[test]
fn turning_vitest_off_leaves_properties_and_reopening_respects_it() {
    let example = Example::new();
    let (off, mode) = after_a_mode_change(&example, Mode::Off);
    assert_eq!(off.layout, PanelLayout::List(Category::Properties));
    assert!(off.tests.is_empty());
    assert_eq!(off.properties, strings(&["small · count < 3"]));
    assert_eq!(mode, Some((Mode::Off, vec![])));
    assert_eq!(example.stored("vitest").0, Mode::Off);
    assert_eq!(example.stored("tla-ts").0, Mode::Auto);
    // A new view, loaded only from the stored preference.
    let reopened = observe(&example, |view, cx| {
        let v = view.read(cx);
        (shown(v), v.ext.settings.get("vitest").map(|p| p.0))
    });
    assert_eq!(reopened.0.layout, PanelLayout::List(Category::Properties));
    assert!(reopened.0.tests.is_empty());
    assert_eq!(reopened.1, Some(Mode::Off));
    // Back to Automatic: the Tests tab returns and the stored choice follows.
    let (auto, mode) = after_a_mode_change(&example, Mode::Auto);
    assert_eq!(auto.layout, TESTS_AND_PROPERTIES());
    assert_eq!(auto.tests.len(), 3);
    assert_eq!(mode.map(|m| m.0), Some(Mode::Auto));
    assert_eq!(example.stored("vitest").0, Mode::Auto);
}

/// With the mode On a plain `.ts` file chosen by hand is read as a TLA-ts model; with Auto
/// plain TypeScript never activates. A boolean export is appended to the temp copy so the
/// model has something to list (the original `counter.ts` has no property).
#[test]
fn a_plain_ts_file_is_a_model_only_when_chosen_in_on_mode() {
    let example = Example::new();
    example.append(
        "src/counter.ts",
        "\nexport const nonneg = () => count >= 0\n",
    );
    let auto = observe(&example, |view, cx| {
        let v = view.read(cx);
        (labels(v, Category::Properties), notice(v))
    });
    assert_eq!(auto.0, strings(&["small · count < 3"]));
    assert!(!auto.1.contains("src/counter.ts"), "{}", auto.1);

    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    open_example(&example, "src/counter.ts", 2200, move |view, cx| {
        view.update(cx, |v, cx| {
            v.set_extension_mode("tla-ts", Mode::On, cx);
            v.use_open_file("tla-ts", cx);
        });
        let view = view.clone();
        when(
            cx,
            "the chosen file is read as a model",
            {
                let seen = view.clone();
                move |cx: &mut App| {
                    let v = seen.read(cx);
                    !v.ext.saving
                        && v.rows(Category::Properties)
                            .iter()
                            .any(|d| d.identity.path.ends_with("counter.ts"))
                }
            },
            move |cx| {
                let v = view.read(cx);
                let row = v
                    .rows(Category::Properties)
                    .iter()
                    .find(|d| d.identity.path.ends_with("counter.ts"))
                    .map(|d| (d.label.clone(), d.relation));
                *report.borrow_mut() = Some((row, labels(v, Category::Properties), notice(v)));
            },
        );
    });
    let (row, listed, line) = seen.borrow_mut().take().expect("observed");
    assert_eq!(
        row,
        Some(("nonneg · count >= 0".into(), Relation::DeclaredHere))
    );
    assert!(listed.contains(&"small · count < 3".to_string()));
    assert!(
        line.contains("src/counter.ts: result applies to the whole model"),
        "{line}"
    );
    assert_eq!(
        example.stored("tla-ts"),
        (Mode::On, vec![PathBuf::from("src/counter.ts")])
    );
}
