//! Read-only view of a Git working tree. Paths are relative to the workspace.
use std::{
    io,
    path::{Path, PathBuf},
};

/// Where a change lives. The order is the one groups are listed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Conflict,
    /// The last commit compared with the index.
    Staged,
    /// The index compared with the working file.
    Unstaged,
    Untracked,
}

/// One file in one group: a partially staged file has two entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub group: Group,
    pub path: PathBuf,
    /// The previous path of a rename.
    pub old_path: Option<PathBuf>,
    /// Git's status letter; `?` for an untracked file, `U` for a conflict.
    pub status: char,
    /// Added and removed lines; `None` when they cannot be counted, as in a binary.
    pub lines: Option<(u32, u32)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    /// `None` on a detached HEAD.
    pub branch: Option<String>,
    /// Sorted by group, then path.
    pub entries: Vec<Entry>,
}

/// The two texts a change compares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sides {
    /// The last commit or the index; empty when the file is new.
    pub old: String,
    /// The index, or empty for a deleted file; `None` when the new side is the working file,
    /// which whoever asks reads or edits.
    pub new: Option<String>,
    /// The file modes before and after, when a change has both and they differ.
    pub modes: Option<(String, String)>,
}

pub trait GitRead: Send + Sync {
    /// Fails with `ErrorKind::Unsupported` when `root` is not under version control.
    fn status(&self, root: &Path) -> io::Result<Status>;
    /// The patch between the two sides `entry.group` compares.
    fn patch(&self, root: &Path, entry: &Entry) -> io::Result<String>;
    /// `None` when the change is not two texts to compare line by line: a conflict, a binary,
    /// a link, a submodule or a file too large. `patch` still describes it.
    fn sides(&self, root: &Path, entry: &Entry) -> io::Result<Option<Sides>>;
}
