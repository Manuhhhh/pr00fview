//! Statement normalization and comparison against an accepted baseline. Plain data, no I/O.
use proofview_core::domain::{
    statement::{StatementState, compare_statements, normalize_statement, snapshot},
    symbols::Theorem,
};

fn thm(name: &str, statement: &str) -> Theorem {
    Theorem {
        name: name.into(),
        line: 1,
        statement: statement.into(),
        has_sorry: false,
    }
}

fn base(items: &[(&str, &str)]) -> Vec<(String, String)> {
    items
        .iter()
        .map(|(n, s)| (n.to_string(), normalize_statement(s)))
        .collect()
}

#[test]
fn whitespace_and_comments_do_not_change_a_statement() {
    let plain = normalize_statement("(x : I32) : m.f x ⦃ i => 0 ≤ i.val ⦄");
    for noisy in [
        "  (x : I32)\n  :   m.f x\t⦃ i => 0 ≤ i.val ⦄  ",
        "(x : I32) -- the input\n : m.f x ⦃ i => 0 ≤ i.val ⦄",
        "(x : I32) /- why -/ : m.f x ⦃ i => 0 ≤ i.val ⦄",
        "(x : I32) /-- doc /- nested -/ still doc -/ : m.f x ⦃ i => 0 ≤ i.val ⦄",
    ] {
        assert_eq!(normalize_statement(noisy), plain, "{noisy:?}");
    }
    assert_eq!(normalize_statement(""), "");
    assert_eq!(normalize_statement(" -- only a comment"), "");
}

#[test]
fn a_comment_separates_tokens_instead_of_gluing_them() {
    assert_eq!(normalize_statement("a/-c-/b"), "a b");
    assert_ne!(normalize_statement("a/-c-/b"), normalize_statement("ab"));
}

#[test]
fn every_real_token_change_is_visible() {
    let a = normalize_statement("m.f x ⦃ i => 0 ≤ i.val ⦄");
    for changed in [
        "m.f x ⦃ i => 0 < i.val ⦄",
        "m.f x ⦃ i => 0 ≤ i.val ∨ True ⦄",
        "M.f x ⦃ i => 0 ≤ i.val ⦄",
        "m.f y ⦃ i => 0 ≤ i.val ⦄",
    ] {
        assert_ne!(normalize_statement(changed), a, "{changed:?}");
    }
}

#[test]
fn comment_markers_inside_strings_are_text_and_an_unterminated_block_is_kept() {
    assert_eq!(
        normalize_statement(r#"s = "a -- b" ∧ t = "/- c""#),
        r#"s = "a -- b" ∧ t = "/- c""#
    );
    assert_eq!(
        normalize_statement(r#"s = "q\" -- r""#),
        r#"s = "q\" -- r""#
    );
    // Not a comment Lean would accept: keep it, so any edit there still shows as a change.
    assert_eq!(
        normalize_statement("p /- never closed"),
        "p /- never closed"
    );
}

#[test]
fn without_a_baseline_nothing_is_called_unchanged() {
    let report = compare_statements(None, &[thm("a", "p")]);
    assert_eq!(report.theorems, [StatementState::NoBaseline]);
    assert!(report.removed.is_empty());
}

#[test]
fn compares_by_exact_name_and_normalized_text() {
    let baseline = base(&[("a", "p"), ("b", "q"), ("gone", "r")]);
    let current = [
        thm("a", "p -- same"),
        thm("b", "q ∧ extra"),
        thm("fresh", "s"),
        thm("a.extra", "p"), // a look-alike name is a new theorem, not `a`
    ];
    let report = compare_statements(Some(&baseline), &current);
    assert_eq!(
        report.theorems,
        [
            StatementState::Unchanged,
            StatementState::Changed,
            StatementState::New,
            StatementState::New
        ]
    );
    assert_eq!(report.removed, ["gone"]);
}

#[test]
fn a_rename_is_a_removal_plus_a_new_theorem() {
    let baseline = base(&[("old", "p")]);
    let report = compare_statements(Some(&baseline), &[thm("new", "p")]);
    assert_eq!(report.theorems, [StatementState::New]);
    assert_eq!(report.removed, ["old"]);
}

#[test]
fn a_repeated_name_on_either_side_is_ambiguous_never_picked() {
    let baseline = base(&[("a", "p"), ("a", "q"), ("b", "r")]);
    let report = compare_statements(Some(&baseline), &[thm("a", "p"), thm("b", "r")]);
    assert_eq!(
        report.theorems,
        [StatementState::Ambiguous, StatementState::Unchanged]
    );
    let baseline = base(&[("a", "p")]);
    let report = compare_statements(Some(&baseline), &[thm("a", "p"), thm("a", "p")]);
    assert_eq!(
        report.theorems,
        [StatementState::Ambiguous, StatementState::Ambiguous]
    );
    // A removed name is listed once even when the baseline repeated it.
    let baseline = base(&[("z", "p"), ("z", "q")]);
    assert_eq!(compare_statements(Some(&baseline), &[]).removed, ["z"]);
}

#[test]
fn accepting_a_snapshot_makes_the_same_theorems_unchanged() {
    let theorems = [thm("a", "p /- c -/"), thm("b", "q")];
    let accepted = snapshot(&theorems);
    assert_eq!(accepted, base(&[("a", "p"), ("b", "q")]));
    let report = compare_statements(Some(&accepted), &theorems);
    assert_eq!(
        report.theorems,
        [StatementState::Unchanged, StatementState::Unchanged]
    );
    assert!(report.removed.is_empty());
}
