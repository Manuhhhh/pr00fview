//! Read-only project navigation. Paths are relative to the workspace, lines are one-based.
use std::{
    io,
    path::{Path, PathBuf},
};

/// A line holding the searched text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub number: usize,
    pub snippet: String,
    /// Occurrences on this line.
    pub count: usize,
}

/// A file that holds the searched text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub path: PathBuf,
    /// Every matching line, in order.
    pub lines: Vec<Match>,
    /// Every occurrence in the file.
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub path: PathBuf,
    pub status: char,
}

pub trait Navigation: Send + Sync {
    fn files(&self, root: &Path) -> io::Result<Vec<PathBuf>>;
    /// One hit for each of `files` holding `query`, ignoring case, in the order given.
    fn search(&self, root: &Path, files: &[PathBuf], query: &str) -> Vec<Hit>;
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
