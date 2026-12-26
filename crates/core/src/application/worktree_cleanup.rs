//! Whether a worktree is no longer used, so an agent may remove it. Whatever is not plainly
//! unused is kept, with the reason.
use crate::ports::worktree::{Loss, RemoveError, Worktrees};
use std::path::{Path, PathBuf};

/// Why a worktree stays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kept {
    /// What every removal refuses, such as the main worktree or the one it is asked from.
    Refused(RemoveError),
    /// A terminal is in this folder of it.
    Terminal(PathBuf),
    /// It is on no branch, which would keep its commits.
    Detached,
    /// No branch is checked out where it is asked from: there is nothing to be merged into.
    NoCurrentBranch,
    Unmerged {
        branch: String,
        into: String,
    },
    /// Modified and untracked files.
    Uncommitted(Vec<PathBuf>),
    /// Files Git was told not to look at, which may hold changes it does not report.
    Unwatched(Vec<PathBuf>),
    /// Repositories of their own in ignored folders, with work that may be nowhere else.
    Repositories(Vec<PathBuf>),
}

/// What removing `folder` would take, when it is unused: asked from `root`, with a terminal
/// in each of `terminals`. `folder` and `terminals` are resolved paths.
pub fn unused(
    worktrees: &dyn Worktrees,
    root: &Path,
    folder: &Path,
    terminals: &[PathBuf],
) -> Result<Loss, Kept> {
    let failed = |e: std::io::Error| Kept::Refused(RemoveError::Git(e.to_string()));
    let loss = worktrees.loss(root, folder).map_err(Kept::Refused)?;
    if let Some(inside) = terminals.iter().find(|t| t.starts_with(folder)) {
        return Err(Kept::Terminal(inside.clone()));
    }
    let branch = loss.branch.clone().ok_or(Kept::Detached)?;
    if !loss.changed.is_empty() {
        return Err(Kept::Uncommitted(loss.changed));
    }
    let unwatched = worktrees.unwatched(folder).map_err(failed)?;
    if !unwatched.is_empty() {
        return Err(Kept::Unwatched(unwatched));
    }
    if !loss.repositories.is_empty() {
        return Err(Kept::Repositories(loss.repositories));
    }
    // The deepest worktree that holds `root` is the one it is in.
    let listed = worktrees.list(root).map_err(failed)?;
    let current = listed
        .into_iter()
        .filter(|w| root.starts_with(&w.folder))
        .max_by_key(|w| w.folder.as_os_str().len())
        .and_then(|w| w.branch)
        .ok_or(Kept::NoCurrentBranch)?;
    let head = loss.head.as_deref();
    let merged = match head {
        Some(head) => worktrees.merged(root, head).map_err(failed)?,
        None => false,
    };
    match merged {
        true => Ok(loss),
        false => Err(Kept::Unmerged {
            branch,
            into: current,
        }),
    }
}
