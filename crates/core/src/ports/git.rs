//! A Git working tree: reading it, and the writes the user asks for. Paths are relative to
//! the workspace.
use crate::domain::compare::Run;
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
    /// A commit compared with one of its parents. Never listed by `status`.
    Committed,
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

/// One block of changed lines, with the two texts it was shown in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub old: String,
    pub new: String,
    pub run: Run,
}

/// What to list of the current branch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    /// Part of the message or the author, or the start of the SHA, ignoring case.
    pub text: String,
    /// Only commits that touched this file or folder, relative to the workspace.
    pub path: Option<PathBuf>,
    /// The commit to list from, so later pages do not shift; `None` is the current one.
    pub from: Option<String>,
    pub skip: usize,
    pub limit: usize,
}

/// One commit, as known without asking any server.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Commit {
    pub sha: String,
    /// More than one for a merge, none for the first commit.
    pub parents: Vec<String>,
    pub author: String,
    /// The author's date in local time, ready to show.
    pub date: String,
    pub subject: String,
    /// The branch's remote had it at the last exchange.
    pub published: bool,
    /// Its web page, when published on a host whose links are known.
    pub link: Option<String>,
}

/// A page of commits, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct History {
    /// `None` on a detached HEAD.
    pub branch: Option<String>,
    /// The commit the list starts at; `None` before the first commit.
    pub tip: Option<String>,
    pub commits: Vec<Commit>,
    /// There are older matches.
    pub more: bool,
}

/// A commit and the parent it is compared with; `None` compares with nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compared {
    pub sha: String,
    pub parent: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommitFiles {
    /// Sorted by path, all of group `Committed`.
    pub entries: Vec<Entry>,
    /// Changed files outside the workspace, which cannot be shown.
    pub outside: usize,
}

/// Everything a branch proposes on top of another one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Proposal {
    pub head: Commit,
    /// The last commit both sides have.
    pub merge_base: String,
    /// Where the base is, as known without asking any server.
    pub base_sha: String,
    /// Commits of the head the base lacks, newest first.
    pub commits: Vec<Commit>,
    pub more: bool,
}

pub trait GitRead: Send + Sync {
    /// Fails with `ErrorKind::Unsupported` when `root` is not under version control.
    fn status(&self, root: &Path) -> io::Result<Status>;
    /// The patch between the two sides `entry.group` compares.
    fn patch(&self, root: &Path, entry: &Entry) -> io::Result<String>;
    /// `None` when the change is not two texts to compare line by line: a conflict, a binary,
    /// a link, a submodule or a file too large. `patch` still describes it.
    fn sides(&self, root: &Path, entry: &Entry) -> io::Result<Option<Sides>>;

    /// The text of a file in the last commit; `None` when it is not there.
    fn committed(&self, root: &Path, path: &Path) -> io::Result<Option<String>> {
        let _ = (root, path);
        Err(io::ErrorKind::Unsupported.into())
    }

    /// The commits of the current branch, without using the network.
    fn history(&self, root: &Path, query: &Query) -> io::Result<History>;
    fn show(&self, root: &Path, sha: &str) -> io::Result<Commit>;
    fn commit_files(&self, root: &Path, compared: &Compared) -> io::Result<CommitFiles>;
    /// Like `patch`, for a file of a commit.
    fn commit_patch(&self, root: &Path, compared: &Compared, entry: &Entry) -> io::Result<String>;
    /// Like `sides`, for a file of a commit: both sides are stored texts.
    fn commit_sides(
        &self,
        root: &Path,
        compared: &Compared,
        entry: &Entry,
    ) -> io::Result<Option<Sides>>;
    /// `None` when either revision is not here or they share no history.
    fn proposal(
        &self,
        root: &Path,
        base: &str,
        head: &str,
        limit: usize,
    ) -> io::Result<Option<Proposal>>;
}

/// Each write first checks that the repository still is what `seen` showed.
pub trait GitWrite: Send + Sync {
    /// Puts the saved working files of `entries` in the index.
    fn stage(&self, root: &Path, seen: &Status, entries: &[Entry]) -> Result<(), WriteError>;
    /// Takes `entries` out of the index; working files are not touched.
    fn unstage(&self, root: &Path, seen: &Status, entries: &[Entry]) -> Result<(), WriteError>;
    /// Puts one block of the saved working file of `entry`, an unstaged change, in the
    /// index; the rest of the index entry and of the index stays.
    fn stage_block(
        &self,
        root: &Path,
        seen: &Status,
        entry: &Entry,
        block: &Block,
    ) -> Result<(), WriteError>;
    /// Takes one block of `entry`, a staged change, out of the index; the working file is
    /// not touched.
    fn unstage_block(
        &self,
        root: &Path,
        seen: &Status,
        entry: &Entry,
        block: &Block,
    ) -> Result<(), WriteError>;
    /// Commits the index, running the user's hooks and signing, and returns the new commit.
    fn commit(&self, root: &Path, seen: &Status, message: &str) -> Result<String, WriteError>;
    /// Sends the shown commit to the branch's remote, never forcing it.
    fn publish(&self, root: &Path, seen: &Status) -> Result<(), WriteError>;
    /// Starts branch `name` at the shown commit and switches to it; no branch is moved and
    /// the index and working files stay.
    fn create_branch(&self, root: &Path, seen: &Status, name: &str) -> Result<(), WriteError>;
    /// Updates what is known of one branch of a remote.
    fn fetch(&self, root: &Path, remote: &str, branch: &str) -> Result<(), WriteError>;
    /// Where the branch is in the remote right now; `None` when it has none.
    fn remote_head(
        &self,
        root: &Path,
        remote: &str,
        branch: &str,
    ) -> Result<Option<String>, WriteError>;
}
