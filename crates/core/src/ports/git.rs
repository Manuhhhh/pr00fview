//! A Git working tree: reading it, and the writes the user asks for. Paths are relative to
//! the workspace.
use std::{
    collections::BTreeMap,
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
    /// Staged paths outside the workspace, from the repository root: a commit takes them too.
    pub outside: Vec<PathBuf>,
    pub revision: Revision,
    /// Where the branch would be published; `None` without a remote or a branch.
    pub upstream: Option<Upstream>,
}

/// The place a branch is published to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upstream {
    pub remote: String,
    pub branch: String,
    /// Commits not there yet, as of the last exchange; `None` when never published.
    pub ahead: Option<u32>,
    /// The repository's web page, for the hosts whose links are known.
    pub web: Option<String>,
}

/// What the repository held when it was shown, so a write never acts on something else.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Revision {
    pub head: Option<String>,
    /// Fingerprint of the whole index.
    pub index: u64,
    /// Fingerprint of each working file that can be staged.
    pub files: BTreeMap<PathBuf, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteError {
    /// The repository or the file is not what was shown.
    Changed,
    /// A merge, rebase or cherry-pick is in progress, or there are conflicts.
    Unfinished,
    NothingStaged,
    EmptyMessage,
    /// What Git or a hook answered.
    Git(String),
    NoRemote,
    /// The remote pushes to more than one address.
    SeveralAddresses,
    /// No branch is checked out to publish.
    Detached,
    /// The remote answered and does not have the commit.
    Rejected(String),
    /// Whether the remote has the commit could not be asked.
    Unconfirmed(String),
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

/// Each write first checks that the repository still is what `seen` showed.
pub trait GitWrite: Send + Sync {
    /// Puts the saved working files of `entries` in the index.
    fn stage(&self, root: &Path, seen: &Status, entries: &[Entry]) -> Result<(), WriteError>;
    /// Takes `entries` out of the index; working files are not touched.
    fn unstage(&self, root: &Path, seen: &Status, entries: &[Entry]) -> Result<(), WriteError>;
    /// Commits the index, running the user's hooks and signing, and returns the new commit.
    fn commit(&self, root: &Path, seen: &Status, message: &str) -> Result<String, WriteError>;
    /// Sends the shown commit to the branch's remote, never forcing it.
    fn publish(&self, root: &Path, seen: &Status) -> Result<(), WriteError>;
}
