use super::*;
use pr00fview_core::ports::highlight::Highlighter;
use verify::{LEAN_SPEC, REQUIRED, RUST_SOURCE};

#[test]
fn a_file_outside_the_project_is_saved_in_its_own_folder() {
    let dir = std::env::temp_dir().join(format!("pr00fview-loose-{}", process::id()));
    let (root, outside) = (dir.join("project"), dir.join("other"));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let (inside, loose) = (root.join("a.txt"), outside.join("b.txt"));
    for file in [&inside, &loose] {
        std::fs::write(file, "old").unwrap();
    }
    let saved = [
        save_document(Some(&root), &inside, "old", "new"),
        save_document(Some(&root), &loose, "old", "new"),
        save_document(None, &loose, "new", "newer"),
    ];
    let read = |file| std::fs::read_to_string(file).unwrap();
    let found = (read(&inside), read(&loose));
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(saved.iter().all(Result::is_ok), "{saved:?}");
    assert_eq!(found, ("new".into(), "newer".into()));
}

#[test]
fn a_file_named_without_a_folder_is_saved_where_it_is() {
    // A bare name is relative to the working folder, which a test must not change.
    let name = format!("pr00fview-bare-{}.txt", process::id());
    let file = Path::new(&name);
    std::fs::write(file, "old").unwrap();
    let saved = save_document(None, file, "old", "new");
    let found = std::fs::read_to_string(file);
    std::fs::remove_file(file).unwrap();
    assert!(saved.is_ok(), "{saved:?}");
    assert_eq!(found.unwrap(), "new");
}

#[test]
fn verification_needs_the_four_inputs_and_the_toolchain() {
    assert_eq!(
        REQUIRED,
        [
            "src/sim/grid_index.rs",
            "verification/GridBounds.lean",
            "verification/check.sh",
            "verification/extract.sh",
            ".aeneas"
        ]
    );
}

/// The colors Settings offers to replace are the ones the built-in theme really emits.
#[test]
fn switched_off_rust_coloring_leaves_rust_plain_and_lean_colored() {
    // The switches belong to the process and other tests move them, so another runs.
    if std::env::var_os("PR00FVIEW_COLORING_TEST").is_none() {
        let name = "tests::switched_off_rust_coloring_leaves_rust_plain_and_lean_colored";
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name])
            .env("PR00FVIEW_COLORING_TEST", "1")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && said.contains("1 passed"), "{said}");
        return;
    }
    let colors = Switched(Arc::new(SyntectHighlighter::new(None)));
    let colored = |name, text| colors.highlight(name, text).iter().any(|l| !l.is_empty());
    assert!(colored("a.rs", "fn a() {}"));
    ui::set_coloring("rust", false);
    assert!(!colored("a.rs", "fn a() {}"));
    assert!(colored("a.lean", "theorem a : True := trivial"));
    ui::set_coloring("rust", true);

    // A page is a template only while Angular is on, and never plain text.
    let (page, bound) = ("a.html", "<a *ngIf=\"b()\">c</a>");
    let template = colors.highlight(page, bound);
    assert_eq!(template, colors.highlight("a.component.html", bound));
    ui::set_coloring("angular", false);
    assert!(colored(page, bound) && colors.highlight(page, bound) != template);
    ui::set_coloring("typescript", false);
    assert!(!colored("a.ts", "let a = 1") && colored("a.jsx", "let a = 1"));
    // JavaScript never depended on it, and keeps its colors.
    for name in ["a.js", "a.mjs", "a.cjs", "a.mts", "a.cts"] {
        assert!(colored(name, "let a = 1"), "{name}");
    }
}

#[test]
fn every_built_in_syntax_color_can_be_chosen() {
    use ui::{SYNTAX, SYNTAX_PLAIN};
    let code = "#[derive(Debug)]\n/// Doc\nfn f<'a, T: Clone>(x: &'a T) -> u8 {\n\
                    let s = \"a\\n\"; let c = 'x'; self.y = 1 + 2.5; // end\n\
                    match x { Some(v) if !v => true, _ => panic!(\"{}\", MAX) }\n}\n";
    let spans = SyntectHighlighter::new(None).highlight("rs", code);
    let offered = |c: u32| c == SYNTAX_PLAIN || SYNTAX.iter().any(|(_, o)| *o == c);
    let colors: Vec<u32> = spans
        .into_iter()
        .flatten()
        .filter_map(|s| s.color)
        .collect();
    assert!(colors.len() > 10);
    for color in colors {
        assert!(offered(color), "{color:06x}");
    }
}

fn statement_target(root: &Path) -> Target {
    Target {
        rust: root.join("src/a.rs"),
        lean: vec![root.join("verification/Spec.lean")],
        module: "a".into(),
    }
}

#[test]
fn statements_are_checked_accepted_and_rechecked_through_the_baseline() {
    use pr00fview_core::domain::statement::StatementState;

    let root = std::env::temp_dir().join(format!("pr00fview-stmts-{}", process::id()));
    std::fs::create_dir_all(root.join("verification")).unwrap();
    let lean = root.join("verification/Spec.lean");
    std::fs::write(&lean, "theorem t : 1 = 1 := by rfl\n").unwrap();
    let target = statement_target(&root);
    let states = |root: &Path| check_target_statements(root, &target).map(|c| c.report.theorems);
    let before = states(&root);
    let check = check_target_statements(&root, &target).unwrap();
    let accepted = accept_target_statements(&root, &target, &check);
    let after = states(&root);
    std::fs::write(&lean, "theorem t : 1 = 2 := by rfl\n").unwrap();
    let edited = states(&root);
    let second = check_target_statements(&root, &target).unwrap();
    let accepted_again = accept_target_statements(&root, &target, &second);
    let reaccepted = states(&root);
    let undone = undo_target_statements(&root, &target);
    let after_undo = states(&root);
    let undone_again = undo_target_statements(&root, &target);
    let outside = check_target_statements(&root.join("elsewhere"), &target);
    std::fs::remove_dir_all(&root).unwrap();
    assert_eq!(before, Ok(vec![StatementState::NoBaseline]));
    assert_eq!(accepted, Ok(()));
    assert_eq!(after, Ok(vec![StatementState::Unchanged]));
    assert_eq!(edited, Ok(vec![StatementState::Changed]));
    assert!(!check.can_undo && second.can_undo);
    assert_eq!(accepted_again, Ok(()));
    assert_eq!(reaccepted, Ok(vec![StatementState::Unchanged]));
    assert_eq!(undone, Ok(()));
    assert_eq!(after_undo, Ok(vec![StatementState::Changed]));
    assert!(undone_again.unwrap_err().contains("nothing to undo"));
    assert!(outside.unwrap_err().contains("outside the workspace"));
}

#[test]
fn one_theorem_is_accepted_through_the_baseline_and_a_stale_check_is_refused() {
    use pr00fview_core::domain::statement::StatementState;

    let root = std::env::temp_dir().join(format!("pr00fview-one-{}", process::id()));
    std::fs::create_dir_all(root.join("verification")).unwrap();
    let lean = root.join("verification/Spec.lean");
    std::fs::write(
        &lean,
        "theorem a : 1 = 1 := by rfl\ntheorem b : 2 = 2 := by rfl\n",
    )
    .unwrap();
    let target = statement_target(&root);
    let first = check_target_statements(&root, &target).unwrap();
    let stale = first.clone();
    let accepted = accept_target_statement(&root, &target, &first, "a");
    let after = check_target_statements(&root, &target).map(|c| c.report.theorems);
    let refused = accept_target_statement(&root, &target, &stale, "b");
    let unchanged = check_target_statements(&root, &target).map(|c| c.report.theorems);
    let outside = accept_target_statement(&root.join("elsewhere"), &target, &first, "a");
    std::fs::remove_dir_all(&root).unwrap();
    assert_eq!(accepted, Ok(()));
    assert_eq!(
        after,
        Ok(vec![StatementState::Unchanged, StatementState::New])
    );
    assert!(refused.unwrap_err().contains("la base cambió"));
    assert_eq!(unchanged, after);
    assert!(outside.unwrap_err().contains("outside the workspace"));
}

#[test]
fn acceptances_are_revoked_and_cleared_through_the_baseline_and_undone() {
    use pr00fview_core::domain::statement::StatementState::{New, NoBaseline, Unchanged};

    let root = std::env::temp_dir().join(format!("pr00fview-revoke-{}", process::id()));
    std::fs::create_dir_all(root.join("verification")).unwrap();
    std::fs::write(
        root.join("verification/Spec.lean"),
        "theorem a : 1 = 1 := by rfl\ntheorem b : 2 = 2 := by rfl\n",
    )
    .unwrap();
    let target = statement_target(&root);
    let check = |root: &Path| check_target_statements(root, &target).unwrap();
    let states = |root: &Path| check(root).report.theorems;
    accept_target_statements(&root, &target, &check(&root)).unwrap();
    let both = states(&root);
    let stale = check(&root);
    let revoked = revoke_target_statement(&root, &target, &stale, "a");
    let after_revoke = states(&root);
    let refused = revoke_target_statement(&root, &target, &stale, "b");
    let undone_revoke = undo_target_statements(&root, &target);
    let after_undo = states(&root);
    let cleared = clear_target_statements(&root, &target, &check(&root));
    let after_clear = check(&root);
    let undone_clear = undo_target_statements(&root, &target);
    let after_undo_clear = states(&root);
    let cleared_again = clear_target_statements(&root, &target, &check(&root));
    let none_left = {
        undo_target_statements(&root, &target).unwrap();
        // Back to no baseline: clearing is an error.
        let first = FsBaseline::new(&root);
        let key = baseline_key(&root, &target).unwrap();
        pr00fview_core::ports::statements::StatementBaseline::clear(&first, &key).unwrap();
        clear_target_statements(&root, &target, &check(&root))
    };
    let outside = revoke_target_statement(&root.join("elsewhere"), &target, &stale, "a");
    std::fs::remove_dir_all(&root).unwrap();
    assert_eq!(both, vec![Unchanged, Unchanged]);
    assert_eq!(revoked, Ok(()));
    assert_eq!(after_revoke, vec![New, Unchanged]);
    assert!(refused.unwrap_err().contains("la base cambió"));
    assert_eq!(undone_revoke, Ok(()));
    assert_eq!(after_undo, vec![Unchanged, Unchanged]);
    assert_eq!(cleared, Ok(()));
    assert_eq!(after_clear.report.theorems, vec![NoBaseline, NoBaseline]);
    assert!(after_clear.can_undo && after_clear.baseline.is_none());
    assert_eq!(undone_clear, Ok(()));
    assert_eq!(after_undo_clear, vec![Unchanged, Unchanged]);
    assert_eq!(cleared_again, Ok(()));
    assert_eq!(none_left.unwrap_err(), "no hay aceptaciones que quitar");
    assert!(outside.unwrap_err().contains("outside the workspace"));
}

#[test]
fn availability_names_the_first_missing_item_in_a_disposable_root() {
    let root = std::env::temp_dir().join(format!("pr00fview-avail-{}", process::id()));
    std::fs::create_dir_all(root.join("src/sim")).unwrap();
    std::fs::write(root.join(RUST_SOURCE), "").unwrap();
    let missing = verify::missing(&root);
    std::fs::remove_dir_all(&root).unwrap();
    assert_eq!(missing.as_deref(), Some(LEAN_SPEC));
}
