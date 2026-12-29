use pr00fview_core::domain::{
    link::Linked,
    statement::StatementState::{self, *},
    symbols::{RustFn, Theorem},
    visibility::{
        StatementFilter, filter_applies, listed_functions, matches_query, nearest_visible,
        rehomed_selection, theorem_listed, theorem_shown, visible_functions,
    },
};
use std::collections::HashMap;

fn theorem(name: &str, statement: &str) -> Theorem {
    Theorem {
        name: name.into(),
        line: 1,
        statement: statement.into(),
        has_sorry: false,
    }
}

fn linked_of(contracts: &[&[&str]]) -> Vec<Linked> {
    contracts
        .iter()
        .enumerate()
        .map(|(i, names)| Linked {
            function: RustFn {
                name: format!("f{i}"),
                line: i + 1,
            },
            contracts: names.iter().map(|n| theorem(n, "s")).collect(),
        })
        .collect()
}

fn states_of(pairs: &[(&str, StatementState)]) -> HashMap<String, StatementState> {
    pairs.iter().map(|(n, s)| ((*n).into(), *s)).collect()
}

#[test]
fn the_default_filter_shows_everything() {
    assert_eq!(StatementFilter::default(), StatementFilter::All);
}

#[test]
fn only_a_known_unchanged_theorem_is_hidden_by_the_filter() {
    for (state, shown) in [
        (Some(Unchanged), false),
        (Some(Changed), true),
        (Some(New), true),
        (Some(NoBaseline), true),
        (Some(Ambiguous), true),
        (None, true),
    ] {
        assert_eq!(theorem_shown(true, state), shown, "{state:?}");
        assert!(theorem_shown(false, state), "{state:?} without the filter");
    }
}

#[test]
fn all_shows_every_function_and_pending_hides_unchanged_only_and_no_contract() {
    let linked = linked_of(&[&["a"], &["b", "c"], &[], &["d"], &["e"], &["f"]]);
    let states = states_of(&[
        ("a", Unchanged),
        ("b", Unchanged),
        ("c", Changed),
        ("d", Changed),
        ("e", Ambiguous),
        ("f", New),
    ]);
    assert_eq!(
        visible_functions(StatementFilter::All, &linked, Some(&states)),
        [0, 1, 2, 3, 4, 5]
    );
    assert_eq!(
        visible_functions(StatementFilter::Pending, &linked, Some(&states)),
        [1, 3, 4, 5]
    );
    assert!(visible_functions(StatementFilter::All, &[], Some(&states)).is_empty());
    assert!(visible_functions(StatementFilter::Pending, &[], Some(&states)).is_empty());
}

#[test]
fn no_baseline_counts_as_pending_and_an_unknown_name_is_never_hidden() {
    let linked = linked_of(&[&["a"], &["ghost"]]);
    let states = states_of(&[("a", NoBaseline)]);
    assert_eq!(
        visible_functions(StatementFilter::Pending, &linked, Some(&states)),
        [0, 1]
    );
}

#[test]
fn without_a_ready_check_the_pending_filter_behaves_as_all() {
    let linked = linked_of(&[&["a"], &[]]);
    assert_eq!(
        visible_functions(StatementFilter::Pending, &linked, None),
        [0, 1]
    );
}

#[test]
fn the_filter_applies_only_when_pending_with_a_ready_check() {
    assert!(filter_applies(StatementFilter::Pending, true));
    assert!(!filter_applies(StatementFilter::Pending, false));
    assert!(!filter_applies(StatementFilter::All, true));
    assert!(!filter_applies(StatementFilter::All, false));
}

#[test]
fn a_query_matches_the_name_or_the_statement_ignoring_their_case() {
    let t = theorem("Grid.One", "Adds TWO");
    assert!(matches_query(&t, ""));
    assert!(matches_query(&t, "grid.one"));
    assert!(matches_query(&t, "two"));
    assert!(!matches_query(&t, "three"));
    // The caller lowercases the query.
    assert!(!matches_query(&t, "Grid"));
}

#[test]
fn a_theorem_is_listed_when_the_filter_and_the_query_both_let_it() {
    let t = theorem("a", "s");
    assert!(theorem_listed(true, Some(Changed), &t, "a"));
    assert!(!theorem_listed(true, Some(Unchanged), &t, "a"));
    assert!(!theorem_listed(true, Some(Changed), &t, "zz"));
    assert!(theorem_listed(false, Some(Unchanged), &t, ""));
}

#[test]
fn a_query_narrows_the_functions_the_filter_shows() {
    // f0 matches but is unchanged, f1 has only an unchanged match beside a changed miss,
    // f2 matches and changed, f3 has no contract.
    let linked = linked_of(&[&["xa"], &["xb", "c"], &["xd"], &[]]);
    let states = states_of(&[
        ("xa", Unchanged),
        ("xb", Unchanged),
        ("c", Changed),
        ("xd", Changed),
    ]);
    let all = StatementFilter::All;
    let pending = StatementFilter::Pending;
    assert_eq!(
        listed_functions(all, &linked, Some(&states), ""),
        [0, 1, 2, 3]
    );
    assert_eq!(
        listed_functions(all, &linked, Some(&states), "x"),
        [0, 1, 2]
    );
    assert_eq!(
        listed_functions(pending, &linked, Some(&states), ""),
        [1, 2]
    );
    assert_eq!(listed_functions(pending, &linked, Some(&states), "x"), [2]);
    assert_eq!(listed_functions(pending, &linked, None, "x"), [0, 1, 2]);
}

#[test]
fn a_hidden_selection_moves_to_the_nearest_visible_function() {
    assert_eq!(nearest_visible(&[1, 4, 5], 4), Some(4));
    assert_eq!(nearest_visible(&[1, 4, 5], 0), Some(1));
    assert_eq!(nearest_visible(&[1, 4, 5], 2), Some(1), "closer one wins");
    assert_eq!(nearest_visible(&[1, 4, 5], 3), Some(4));
    assert_eq!(
        nearest_visible(&[1, 5], 3),
        Some(1),
        "a tie goes to the earlier"
    );
    assert_eq!(nearest_visible(&[1, 4], 9), Some(4));
    assert_eq!(nearest_visible(&[], 2), None);
}

#[test]
fn the_selection_moves_only_when_a_narrowed_list_hides_it() {
    assert_eq!(rehomed_selection(true, &[1, 4], 3), Some(4));
    assert_eq!(rehomed_selection(true, &[1, 4], 4), None);
    assert_eq!(rehomed_selection(true, &[], 2), None);
    assert_eq!(rehomed_selection(false, &[1, 4], 3), None);
}
