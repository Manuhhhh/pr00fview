//! The working folders of a repository: listing them, adding one with its branch and removing
//! one without losing work. Everything here blocks.
use std::{
    io,
    path::{Path, PathBuf},
};

/// One working folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Worktree {
    pub folder: PathBuf,
    /// `None` on a detached HEAD.
    pub branch: Option<String>,
    pub head: Option<String>,
    /// The one the repository was made with.
    pub main: bool,
    pub locked: bool,
    /// Its folder is gone.
    pub missing: bool,
}

/// What a creation would do, looked at before anything is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub branch: String,
    pub folder: PathBuf,
    /// The commit it starts at.
    pub start: String,
    /// Git would run a program after creating it.
    pub hook: bool,
}

/// What an attempt that failed halfway created and did not remove.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Left {
    pub folder: Option<PathBuf>,
    pub branch: Option<String>,
    pub start: String,
    /// Fingerprint of the files of `folder` when it failed.
    pub files: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CreateError {
    BranchTaken(String),
    FolderTaken(PathBuf),
    /// Nothing to start from: no commit yet, or a name that is not one.
    NoStart,
    /// What Git answered; nothing was left behind.
    Git(String),
    Halfway {
        reason: String,
        left: Left,
    },
}

/// What removing a folder would take with it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Loss {
    pub branch: Option<String>,
    pub head: Option<String>,
    /// Modified and untracked files: with any, it is not removed.
    pub changed: Vec<PathBuf>,
    /// Untracked entries that only tools leave behind, discarded before the folder is removed.
    pub leftovers: Vec<PathBuf>,
    /// Files and folders Git ignores or was told not to look at.
    pub ignored: Vec<PathBuf>,
    /// Repositories of their own in those, with work that may be nowhere else.
    pub repositories: Vec<PathBuf>,
    /// Fingerprint of what those hold.
    pub contents: u64,
    /// Commits on no other branch, remote or tag, newest first: `<short id> <subject>`.
    pub commits: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoveError {
    /// Git does not list that folder.
    Unknown,
    Main,
    Locked,
    /// It holds the folder open in the window.
    Open,
    /// Another worktree is inside it.
    Holds(PathBuf),
    Missing,
    /// A merge, rebase or cherry-pick is in progress in it.
    Unfinished,
    Modified(Vec<PathBuf>),
    /// Without a branch, nothing would keep these commits.
    Unreachable(Vec<String>),
    /// It is not what was shown.
    Changed,
    Git(String),
}

pub trait Worktrees: Send + Sync {
    /// The main one first. `ErrorKind::Unsupported` when `root` is not under Git.
    fn list(&self, root: &Path) -> io::Result<Vec<Worktree>>;
    /// Full names of the local and remote branches one can start from, the latest first.
    fn starts(&self, root: &Path) -> io::Result<Vec<String>>;
    /// Checks the name and the folder; `start` is the current commit when `None`.
    fn plan(&self, root: &Path, branch: &str, start: Option<&str>) -> Result<Plan, CreateError>;
    /// Creates the branch and its folder, never over something that exists. Hooks run only
    /// with `hooks`. Gives what a hook that failed said: the folder is there all the same.
    fn create(&self, root: &Path, plan: &Plan, hooks: bool) -> Result<Option<String>, CreateError>;
    /// Removes what a failed attempt left, unless it changed since.
    fn undo(&self, root: &Path, left: &Left) -> Result<(), RemoveError>;
    fn loss(&self, root: &Path, folder: &Path) -> Result<Loss, RemoveError>;
    /// Removes the folder if it still is what `seen` says; its branch stays. Never forces.
    fn remove(&self, root: &Path, folder: &Path, seen: &Loss) -> Result<(), RemoveError>;
    /// Whether what is checked out at `root` has the commit `commit`.
    fn merged(&self, root: &Path, commit: &str) -> io::Result<bool>;
    /// Files of the worktree `folder` that are there and Git was told to take as unchanged.
    fn unwatched(&self, folder: &Path) -> io::Result<Vec<PathBuf>>;
    /// Ignored files, such as `.env`, that a new folder would not have. Not those inside a
    /// folder that is ignored whole.
    fn private_files(&self, root: &Path) -> io::Result<Vec<PathBuf>>;
    /// Copies one of them to the same place in `folder`, never over another nor through a link.
    fn copy(&self, root: &Path, folder: &Path, file: &Path) -> io::Result<()>;
}
