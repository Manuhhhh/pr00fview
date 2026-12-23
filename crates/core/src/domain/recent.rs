//! The order of the recently opened workspaces.
use std::path::PathBuf;

/// How many workspaces are remembered.
pub const LIMIT: usize = 10;

/// `list` with `root` once: where the user has it, or first when it is new. At most
/// [`LIMIT`] long. `same` says whether two paths name one folder.
pub fn remember(
    mut list: Vec<PathBuf>,
    root: PathBuf,
    same: impl Fn(&PathBuf, &PathBuf) -> bool,
) -> Vec<PathBuf> {
    match list.iter().position(|p| same(p, &root)) {
        Some(at) => list[at] = root,
        None => list.insert(0, root),
    }
    list.truncate(LIMIT);
    list
}

/// `list` with the entry `moved` put where `onto` is; unchanged when either is missing.
pub fn reorder(
    mut list: Vec<PathBuf>,
    moved: &PathBuf,
    onto: &PathBuf,
    same: impl Fn(&PathBuf, &PathBuf) -> bool,
) -> Vec<PathBuf> {
    let at = |wanted: &PathBuf| list.iter().position(|p| same(p, wanted));
    if let (Some(from), Some(to)) = (at(moved), at(onto)) {
        let entry = list.remove(from);
        list.insert(to, entry);
    }
    list
}
