//! The recently opened workspaces of this user. Every method blocks.
use std::{
    io,
    path::{Path, PathBuf},
};

/// A workspace that was opened before and still exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recent {
    pub root: PathBuf,
    pub name: String,
    /// Whether this is the folder that is open now.
    pub current: bool,
}

pub trait RecentWorkspaces: Send + Sync {
    /// In the order the user keeps them, new ones first. Folders that no longer exist are left out; an unreadable list is empty.
    fn list(&self, current: Option<&Path>) -> Vec<Recent>;
    /// The workspace opened last, when it is still listed and there.
    fn last(&self) -> Option<PathBuf> {
        None
    }
    /// Puts the listed `moved` where `onto` is.
    fn reorder(&self, moved: &Path, onto: &Path) -> io::Result<()>;
    /// Stores `root` as the last one opened, keeping its place if it is listed.
    fn remember(&self, root: &Path) -> io::Result<()>;
    /// Takes `root` off the list. The folder itself is not touched.
    fn forget(&self, root: &Path) -> io::Result<()>;
    /// Restore a removed entry without changing the last opened workspace.
    fn restore(&self, _root: &Path, _position: usize) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// The name its project manifest declares, or else the folder name. Runs nothing.
    fn name(&self, root: &Path) -> String;
}
