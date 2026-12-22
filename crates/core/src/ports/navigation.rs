//! Read-only project navigation. Paths are relative to the workspace, lines are one-based.
use std::{
    io,
    ops::Range,
    path::{Path, PathBuf},
};

/// One occurrence of the searched text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub number: usize,
    /// The bytes it takes in its line.
    pub column: Range<usize>,
    /// The line, or the part of it around the match.
    pub snippet: String,
    /// The bytes of the match in `snippet`.
    pub at: Range<usize>,
}

/// A file that holds the searched text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub path: PathBuf,
    /// Every occurrence, in order.
    pub matches: Vec<Match>,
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
