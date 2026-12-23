//! Read-only project navigation. Paths are relative to the workspace, lines are one-based.
use std::{
    io,
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

/// Characters kept before a match, so a long line still shows it.
const BEFORE_MATCH: usize = 24;
const SNIPPET_CHARS: usize = 240;

/// One occurrence of the searched text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub number: usize,
    /// The bytes it takes in its line.
    pub column: Range<usize>,
    /// The whole line, shared by every match on it: a search may find very many.
    pub line: Arc<str>,
}

impl Match {
    /// The part of the line around the match, and where the match is in it. Made only for
    /// the matches on screen.
    pub fn snippet(&self) -> (String, Range<usize>) {
        let (line, column) = (&*self.line, &self.column);
        let indent = line.len() - line.trim_start().len();
        let start = line[..column.start]
            .char_indices()
            .rev()
            .nth(BEFORE_MATCH - 1)
            .map_or(0, |(at, _)| at)
            .max(indent.min(column.start));
        let cut = if start > indent { "…" } else { "" };
        let shown: String = line[start..].chars().take(SNIPPET_CHARS).collect();
        let at = cut.len() + column.start - start;
        let end = (at + column.len()).min(cut.len() + shown.len());
        (format!("{cut}{shown}"), at..end)
    }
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
    /// What `files` leaves out, each with whether it is a folder. Nothing inside such a
    /// folder is listed: it may hold a great many files.
    fn hidden(&self, root: &Path) -> Vec<(PathBuf, bool)> {
        let _ = root;
        Vec::new()
    }
    /// What `path` holds, one level deep, each with whether it is a folder.
    fn folder(&self, root: &Path, path: &Path) -> Vec<(PathBuf, bool)> {
        let _ = (root, path);
        Vec::new()
    }
    /// Puts `root` under version control.
    fn init(&self, root: &Path) -> io::Result<()> {
        let _ = root;
        Err(io::ErrorKind::Unsupported.into())
    }
    /// Fails with `ErrorKind::Unsupported` when `root` is not under version control.
    fn changes(&self, root: &Path) -> io::Result<Vec<Change>>;
    fn diff(&self, root: &Path, change: &Change) -> io::Result<String>;
    /// The patch of each of `changes`, in their order. Unlike `diff`, one never includes what
    /// is below its path, which is a change of its own.
    fn diffs(&self, root: &Path, changes: &[Change]) -> Vec<io::Result<String>> {
        changes.iter().map(|c| self.diff(root, c)).collect()
    }
}
