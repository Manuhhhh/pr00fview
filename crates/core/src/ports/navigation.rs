//! Read-only project navigation. Paths are relative to the workspace, lines are one-based.
use std::{
    io,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub path: PathBuf,
    pub line: usize,
    pub snippet: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub path: PathBuf,
    pub status: char,
}

pub trait Navigation: Send + Sync {
    fn files(&self, root: &Path) -> io::Result<Vec<PathBuf>>;
    fn search(&self, root: &Path, files: &[PathBuf], query: &str, limit: usize) -> Vec<Hit>;
    fn read(&self, root: &Path, path: &Path) -> io::Result<String>;
    /// Puts `root` under version control.
    fn init(&self, root: &Path) -> io::Result<()> {
        let _ = root;
        Err(io::ErrorKind::Unsupported.into())
    }
    /// Fails with `ErrorKind::Unsupported` when `root` is not under version control.
    fn changes(&self, root: &Path) -> io::Result<Vec<Change>>;
    fn diff(&self, root: &Path, change: &Change) -> io::Result<String>;
}
