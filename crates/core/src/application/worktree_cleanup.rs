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

/// What removing `folder` would take, when it is unused: asked from `root`. `terminals` gives
/// the folders with a terminal or a declared command; they and `folder` are resolved paths.
pub fn unused(
    worktrees: &dyn Worktrees,
    root: &Path,
    folder: &Path,
    terminals: impl FnOnce() -> std::io::Result<Vec<PathBuf>>,
) -> Result<Loss, Kept> {
    let failed = |e: std::io::Error| Kept::Refused(RemoveError::Git(e.to_string()));
    let loss = worktrees.loss(root, folder).map_err(Kept::Refused)?;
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
    if !merged {
        return Err(Kept::Unmerged {
            branch,
            into: current,
        });
    }
    // Asked last: one may have been opened while Git was looked at.
    let terminals = terminals().map_err(failed)?;
    match terminals.into_iter().find(|t| t.starts_with(folder)) {
        Some(inside) => Err(Kept::Terminal(inside)),
        None => Ok(loss),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::worktree::{CreateError, Left, Plan, Worktree};
    use std::{cell::Cell, io};

    /// One merged and clean worktree beside the main one, which counts when Git was asked
    /// the last thing about it.
    #[derive(Default)]
    struct Unused(std::sync::atomic::AtomicBool);

    impl Worktrees for Unused {
        fn list(&self, _: &Path) -> io::Result<Vec<Worktree>> {
            Ok(vec![Worktree {
                folder: "/w/main".into(),
                branch: Some("main".into()),
                ..Worktree::default()
            }])
        }
        fn loss(&self, _: &Path, _: &Path) -> Result<Loss, RemoveError> {
            Ok(Loss {
                branch: Some("done".into()),
                head: Some("1".into()),
                ..Loss::default()
            })
        }
        fn merged(&self, _: &Path, _: &str) -> io::Result<bool> {
            self.0.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(true)
        }
        fn unwatched(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
            Ok(Vec::new())
        }
        fn starts(&self, _: &Path) -> io::Result<Vec<String>> {
            unimplemented!()
        }
        fn plan(&self, _: &Path, _: &str, _: Option<&str>) -> Result<Plan, CreateError> {
            unimplemented!()
        }
        fn create(&self, _: &Path, _: &Plan, _: bool) -> Result<Option<String>, CreateError> {
            unimplemented!()
        }
        fn undo(&self, _: &Path, _: &Left) -> Result<(), RemoveError> {
            unimplemented!()
        }
        fn remove(&self, _: &Path, _: &Path, _: &Loss) -> Result<(), RemoveError> {
            unimplemented!()
        }
        fn private_files(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
            unimplemented!()
        }
        fn copy(&self, _: &Path, _: &Path, _: &Path) -> io::Result<()> {
            unimplemented!()
        }
    }

    #[test]
    fn a_terminal_opened_while_git_is_looked_at_keeps_the_worktree() {
        let git = Unused::default();
        let asked = Cell::new(false);
        let terminals = || {
            asked.set(true);
            // Opened once Git had answered everything.
            let opened = git.0.load(std::sync::atomic::Ordering::SeqCst);
            Ok(opened.then(|| "/w/done".into()).into_iter().collect())
        };
        let kept = unused(&git, Path::new("/w/main"), Path::new("/w/done"), terminals);
        assert!(asked.get());
        assert_eq!(kept.unwrap_err(), Kept::Terminal("/w/done".into()));
    }
}
