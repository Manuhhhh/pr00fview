//! What each system does its own way. Whatever a system cannot do yet is refused with
//! `Unsupported`, never done by halves.
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

use pr00fview_core::domain::files::plain;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub(crate) use unix::*;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::*;

/// The user's folders for what a program keeps.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Folder {
    Config,
    State,
    Cache,
    Data,
}

/// A folder of the user: the one an absolute `XDG_*` names, or the usual one of the system.
pub(crate) fn folder(which: Folder) -> Option<PathBuf> {
    let variable = match which {
        Folder::Config => "XDG_CONFIG_HOME",
        Folder::State => "XDG_STATE_HOME",
        Folder::Cache => "XDG_CACHE_HOME",
        Folder::Data => "XDG_DATA_HOME",
    };
    absolute(variable).or_else(|| usual_folder(which))
}

fn absolute(variable: &str) -> Option<PathBuf> {
    env::var_os(variable)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

/// The user's own folder, as `~` means it.
pub(crate) fn home() -> Option<PathBuf> {
    env::var_os(HOME).map(PathBuf::from)
}

/// The one name of an existing file or folder, however it was written: links are followed and
/// the case is the one on disk.
pub(crate) fn real_path(path: &Path) -> io::Result<PathBuf> {
    fs::canonicalize(path).map(plain)
}

/// [`real_path`], or the path as given when nothing is there.
pub(crate) fn known_path(path: &Path) -> PathBuf {
    real_path(path).unwrap_or_else(|_| path.to_path_buf())
}
