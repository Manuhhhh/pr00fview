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
    /// Newest first. Folders that no longer exist are left out; an unreadable list is empty.
    fn list(&self, current: Option<&Path>) -> Vec<Recent>;
    /// Stores `root` as the newest workspace.
    fn remember(&self, root: &Path) -> io::Result<()>;
    /// Takes `root` off the list. The folder itself is not touched.
    fn forget(&self, root: &Path) -> io::Result<()>;
    /// The name its project manifest declares, or else the folder name. Runs nothing.
    fn name(&self, root: &Path) -> String;
}
