//! Statement normalization and comparison against an accepted baseline. Plain data, no I/O.
use pr00fview_core::domain::{
    statement::{
        StatementState, accept_theorem, compare_statements, normalize_statement, revoke_theorem,
        snapshot,
    },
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

fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
    items
        .iter()
        .map(|(n, s)| (n.to_string(), s.to_string()))
        .collect()
}

#[test]
fn accepting_one_replaces_its_entry_in_place_and_keeps_the_rest() {
    let baseline = pairs(&[("a", "1"), ("b", "2"), ("c", "3")]);
    let snap = pairs(&[("a", "9"), ("b", "8"), ("c", "3")]);
    let out = accept_theorem(Some(&baseline), &snap, "b").unwrap();
    assert_eq!(out, pairs(&[("a", "1"), ("b", "8"), ("c", "3")]));
}

#[test]
fn accepting_a_new_theorem_appends_it() {
    let baseline = pairs(&[("a", "1")]);
    let snap = pairs(&[("n", "5"), ("a", "1")]);
    let out = accept_theorem(Some(&baseline), &snap, "n").unwrap();
    assert_eq!(out, pairs(&[("a", "1"), ("n", "5")]));
}

#[test]
fn accepting_one_without_a_baseline_starts_with_only_that_one() {
    let snap = pairs(&[("a", "1"), ("b", "2")]);
    assert_eq!(
        accept_theorem(None, &snap, "b").unwrap(),
        pairs(&[("b", "2")])
    );
}

#[test]
fn accepting_a_disappeared_theorem_removes_it() {
    let baseline = pairs(&[("a", "1"), ("gone", "2"), ("c", "3")]);
    let snap = pairs(&[("a", "7"), ("c", "3")]);
    let out = accept_theorem(Some(&baseline), &snap, "gone").unwrap();
    assert_eq!(out, pairs(&[("a", "1"), ("c", "3")]));
}

#[test]
fn accepting_an_ambiguous_or_unknown_name_is_an_error() {
    let dup = pairs(&[("a", "1"), ("a", "2")]);
    let snap = pairs(&[("a", "1")]);
    assert!(accept_theorem(Some(&dup), &snap, "a").is_err());
    let dup_snap = pairs(&[("a", "1"), ("a", "2")]);
    assert!(accept_theorem(Some(&snap), &dup_snap, "a").is_err());
    assert!(accept_theorem(None, &dup_snap, "a").is_err());
    // A name that is repeated in the baseline is ambiguous even when it vanished from the snapshot.
    assert!(accept_theorem(Some(&dup), &[], "a").is_err());
    assert!(accept_theorem(Some(&snap), &snap, "nope").is_err());
    assert!(accept_theorem(None, &[], "nope").is_err());
}

#[test]
fn revoking_one_keeps_the_rest_identical_and_in_order() {
    let baseline = pairs(&[("a", "1"), ("b", "2"), ("c", "3")]);
    assert_eq!(
        revoke_theorem(Some(&baseline), "b").unwrap(),
        pairs(&[("a", "1"), ("c", "3")])
    );
}

#[test]
fn revoking_the_last_entry_leaves_an_empty_baseline_not_none() {
    let baseline = pairs(&[("a", "1")]);
    assert_eq!(
        revoke_theorem(Some(&baseline), "a").unwrap(),
        Vec::<(String, String)>::new()
    );
}

#[test]
fn revoking_an_absent_repeated_or_baselineless_name_is_an_error() {
    let baseline = pairs(&[("a", "1"), ("a", "2"), ("b", "3")]);
    assert!(revoke_theorem(Some(&baseline), "nope").is_err());
    assert!(revoke_theorem(Some(&baseline), "a").is_err());
    assert!(revoke_theorem(None, "a").is_err());
    assert!(revoke_theorem(Some(&[]), "a").is_err());
}
