//! The order of the recently opened workspaces.
use std::path::PathBuf;

/// How many workspaces are remembered.
pub const LIMIT: usize = 10;

/// `list` with `root` as the newest entry, once and at most [`LIMIT`] long. `same` says
/// whether two paths name one folder.
pub fn remember(
    list: Vec<PathBuf>,
    root: PathBuf,
    same: impl Fn(&PathBuf, &PathBuf) -> bool,
) -> Vec<PathBuf> {
    let older: Vec<PathBuf> = list.into_iter().filter(|p| !same(p, &root)).collect();
    std::iter::once(root).chain(older).take(LIMIT).collect()
}
