use std::path::PathBuf;

use pr00fview_core::domain::recent::{LIMIT, remember};

fn paths(names: &[&str]) -> Vec<PathBuf> {
    names.iter().map(PathBuf::from).collect()
}

fn opened(list: &[&str], root: &str) -> Vec<PathBuf> {
    remember(paths(list), root.into(), |a, b| a == b)
}

#[test]
fn the_opened_workspace_becomes_the_newest() {
    assert_eq!(opened(&["/a", "/b"], "/c"), paths(&["/c", "/a", "/b"]));
}

#[test]
fn reopening_a_workspace_moves_it_without_repeating_it() {
    assert_eq!(
        opened(&["/a", "/b", "/c"], "/b"),
        paths(&["/b", "/a", "/c"])
    );
}

#[test]
fn the_oldest_entries_are_dropped_beyond_the_limit() {
    let old: Vec<PathBuf> = (0..LIMIT).map(|n| format!("/{n}").into()).collect();
    let list = remember(old, "/new".into(), |a, b| a == b);
    assert_eq!(list.len(), LIMIT);
    assert_eq!(list[0], PathBuf::from("/new"));
    assert!(!list.contains(&PathBuf::from(format!("/{}", LIMIT - 1))));
}
