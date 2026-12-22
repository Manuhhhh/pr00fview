//! Drift between two lists of (function name, hash). Plain data, no I/O.
use pr00fview_core::domain::drift::{ContentHash, Drift, DriftKind, drift};

fn h(s: &str) -> ContentHash {
    ContentHash(s.to_string())
}

fn list(items: &[(&str, &str)]) -> Vec<(String, ContentHash)> {
    items.iter().map(|(n, x)| (n.to_string(), h(x))).collect()
}

fn d(name: &str, kind: DriftKind) -> Drift {
    Drift {
        name: name.to_string(),
        kind,
    }
}

#[test]
fn identical_lists_have_no_drift() {
    let a = list(&[("f", "1"), ("g", "2")]);
    assert!(drift(&a, &a).is_empty());
}

#[test]
fn empty_inputs() {
    assert!(drift(&[], &[]).is_empty());
    assert_eq!(drift(&[], &list(&[("a", "1")])), [d("a", DriftKind::Added)]);
    assert_eq!(
        drift(&list(&[("a", "1")]), &[]),
        [d("a", DriftKind::Removed)]
    );
}

#[test]
fn reports_changed_added_removed_sorted_by_name() {
    let prev = list(&[("zeta", "1"), ("keep", "2"), ("gone", "3"), ("edit", "4")]);
    let cur = list(&[("new", "9"), ("edit", "5"), ("keep", "2"), ("zeta", "1")]);
    assert_eq!(
        drift(&prev, &cur),
        [
            d("edit", DriftKind::Changed),
            d("gone", DriftKind::Removed),
            d("new", DriftKind::Added),
        ]
    );
}

#[test]
fn reordering_alone_is_not_drift_and_output_is_deterministic() {
    let prev = list(&[("a", "1"), ("b", "2"), ("c", "3")]);
    let cur = list(&[("c", "3"), ("a", "1"), ("b", "2")]);
    assert!(drift(&prev, &cur).is_empty());
    let p2 = list(&[("b", "1"), ("a", "1")]);
    let c2 = list(&[("a", "2"), ("b", "2")]);
    assert_eq!(drift(&p2, &c2), drift(&p2, &c2));
    assert_eq!(
        drift(&p2, &c2),
        [d("a", DriftKind::Changed), d("b", DriftKind::Changed)]
    );
}

#[test]
fn duplicate_names_pair_by_occurrence_order() {
    let prev = list(&[("f", "1"), ("f", "2")]);
    assert!(drift(&prev, &prev).is_empty());
    // Second occurrence edited.
    assert_eq!(
        drift(&prev, &list(&[("f", "1"), ("f", "3")])),
        [d("f", DriftKind::Changed)]
    );
    // Extra occurrence is Added; a missing one is Removed.
    assert_eq!(
        drift(&prev, &list(&[("f", "1"), ("f", "2"), ("f", "7")])),
        [d("f", DriftKind::Added)]
    );
    assert_eq!(
        drift(&prev, &list(&[("f", "1")])),
        [d("f", DriftKind::Removed)]
    );
    // Swapped occurrences are both Changed (order is part of identity).
    assert_eq!(
        drift(&prev, &list(&[("f", "2"), ("f", "1")])),
        [d("f", DriftKind::Changed), d("f", DriftKind::Changed)]
    );
}
