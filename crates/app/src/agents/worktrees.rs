//! `pr00fview --agents worktree`: listing and removing worktrees.
use super::{command_folder, explain, fail, plain, switched_off};
use pr00fview_core::{
    application::worktree_cleanup::{Kept, unused},
    domain::agent::AiFeature,
    ports::{
        git::GitRead,
        worktree::{RemoveError, Worktree, Worktrees},
    },
};
use std::{
    collections::BTreeSet,
    fmt::Write,
    io,
    path::{Path, PathBuf},
};
use verify_core::terminal::agents::{self, Error, Refused};

/// Files of a worktree named in a reason.
pub(super) const MAX_NAMED: usize = 5;

/// A path as it compares with the others.
pub(super) fn resolved(folder: PathBuf) -> PathBuf {
    folder.canonicalize().map_or(folder, plain)
}

/// Where the command is called from, the worktrees of its repository and the folders with a
/// terminal. `Err` with the exit code once it said why they cannot be known.
pub(super) fn surroundings() -> Result<(PathBuf, Vec<Worktree>, Vec<PathBuf>), i32> {
    let env = std::env::vars_os().collect();
    let failed = |e: io::Error| {
        eprintln!("pr00fview: the worktrees cannot be read: {e}");
        1
    };
    // Without them nothing can be called unused.
    let terminals = agents::folders(&env).map_err(|e| fail(&e))?;
    let terminals = terminals.into_iter().map(resolved).collect();
    let root = command_folder().map_err(failed)?;
    let listed = verify_core::navigation::Project
        .list(&root)
        .map_err(failed)?;
    Ok((root, listed, terminals))
}

pub fn worktree_list() -> i32 {
    let (root, listed, terminals) = match surroundings() {
        Ok(found) => found,
        Err(code) => return code,
    };
    print!("{}", worktree_lines(&root, listed, &terminals));
    0
}

/// Once no task is left: the linked worktrees that can be removed or hold unfinished work.
/// The task is done already, so what cannot be read only warns.
pub(super) fn warn_leftover_worktrees() {
    use verify_core::navigation::Project;
    let listing = command_folder().and_then(|root| Ok((Project.list(&root)?, root)));
    let (listed, root) = match listing {
        Ok(found) => found,
        // Outside Git there are none, and nothing to say.
        Err(e) if e.kind() == io::ErrorKind::Unsupported => return,
        Err(e) => return eprintln!("pr00fview: the worktrees cannot be read: {e}"),
    };
    let main = listed.iter().find(|w| w.main);
    let main = main.map_or_else(|| root.clone(), |w| w.folder.clone());
    let linked: Vec<_> = listed.into_iter().filter(|w| !w.main).collect();
    if linked.is_empty() {
        return;
    }
    // Without them nothing is called unused.
    let terminals = match agents::folders(&std::env::vars_os().collect()) {
        Ok(folders) => Some(folders.into_iter().map(resolved).collect::<Vec<_>>()),
        Err(Error::Outside) => None,
        Err(e) => {
            fail(&e);
            None
        }
    };
    let mut out = String::new();
    for worktree in linked {
        let folder = resolved(worktree.folder);
        let asked = || Ok(terminals.clone().unwrap_or_default());
        let verdict = match unused(&Project, &root, &folder, asked) {
            Ok(_) if terminals.is_some() => "unused, can be removed".into(),
            Ok(_) => "merged, with nothing uncommitted; open terminals are unknown".into(),
            Err(why @ Kept::Uncommitted(_)) => reason(&why),
            // Another reason may come first, such as being on no branch or being the one
            // this is asked from: ask what it holds from the main worktree.
            Err(_) => match held(&main, &folder) {
                Some(why) => why,
                None => continue,
            },
        };
        let branch = worktree.branch.as_deref().unwrap_or("no branch");
        let _ = writeln!(out, "- {} [{branch}]: {verdict}", folder.display());
    }
    if !out.is_empty() {
        print!("No task is left. Worktrees left over (nothing was removed):\n{out}");
    }
}

/// The work that would be left behind in `folder`, asked from the main worktree.
pub(super) fn held(main: &Path, folder: &Path) -> Option<String> {
    let git = verify_core::navigation::Project;
    match git.loss(main, folder) {
        Ok(loss) if !loss.changed.is_empty() => Some(reason(&Kept::Uncommitted(loss.changed))),
        Err(why @ RemoveError::Unfinished) => Some(reason(&Kept::Refused(why))),
        // Git is not asked what a locked one would lose: read its changes.
        Err(RemoveError::Locked) => {
            let entries = git.status(folder).ok()?.entries;
            let changed: BTreeSet<PathBuf> = entries.into_iter().map(|e| e.path).collect();
            let changed: Vec<PathBuf> = changed.into_iter().collect();
            (!changed.is_empty()).then(|| {
                let files = named(&changed);
                format!("it is locked and has uncommitted or untracked files: {files}")
            })
        }
        _ => None,
    }
}

/// Each worktree, and whether it is unused.
pub(super) fn worktree_lines(root: &Path, listed: Vec<Worktree>, terminals: &[PathBuf]) -> String {
    let git = verify_core::navigation::Project;
    let mut out = String::new();
    for worktree in listed {
        let folder = resolved(worktree.folder);
        let branch = worktree.branch.as_deref().unwrap_or("no branch");
        let verdict = match unused(&git, root, &folder, || Ok(terminals.to_vec())) {
            Ok(_) => "unused, can be removed".into(),
            Err(why) => format!("kept, {}", reason(&why)),
        };
        let _ = writeln!(out, "- {} [{branch}]: {verdict}", folder.display());
    }
    out
}

pub fn worktree_remove(target: &str) -> i32 {
    // Removing what a worker left is part of closing it.
    if let Some(off) = switched_off(AiFeature::Close, Refused::CloseOff) {
        return fail(&off);
    }
    let (root, listed, _) = match surroundings() {
        Ok(found) => found,
        Err(code) => return code,
    };
    let folder = match removed_folder(target, listed) {
        Ok(folder) => folder,
        Err(why) => {
            eprintln!("pr00fview: nothing was removed: {why}");
            return 1;
        }
    };
    let git = verify_core::navigation::Project;
    let env = std::env::vars_os().collect();
    // Asked again, after what Git says: one may have been opened meanwhile.
    let terminals = || {
        let folders = agents::folders(&env).map_err(|e| io::Error::other(format!("{e:?}")))?;
        Ok(folders.into_iter().map(resolved).collect())
    };
    let done = unused(&git, &root, &folder, terminals).and_then(|loss| {
        git.remove(&root, &folder, &loss).map_err(Kept::Refused)?;
        Ok(loss)
    });
    match done {
        Ok(loss) => {
            let branch = loss.branch.unwrap_or_default();
            println!(
                "Removed the worktree {}. The branch {branch} is kept.",
                folder.display()
            );
            if !loss.leftovers.is_empty() {
                println!("Discarded tool leftovers: {}", named(&loss.leftovers));
            }
            if !loss.ignored.is_empty() {
                println!("Its ignored files went with it: {}", named(&loss.ignored));
            }
            forget_commands(&folder);
            0
        }
        Err(why) => {
            eprintln!("pr00fview: {} was kept: {}", folder.display(), reason(&why));
            1
        }
    }
}

/// Prunes the commands declared in the removed `folder`. The worktree is gone either way.
pub(super) fn forget_commands(folder: &Path) {
    let env = std::env::vars_os().collect();
    match agents::forget_commands(&env, folder) {
        Ok((forgotten, kept)) => {
            if forgotten > 0 {
                println!(
                    "Commands declared there, now pruned: {forgotten}. \
                     The repository keeps its approvals."
                );
            }
            if kept > 0 {
                println!(
                    "Queued or running commands there, kept: {kept}. See `command list --all`."
                );
            }
        }
        Err(why) => eprintln!(
            "pr00fview: the commands declared there were not pruned: {}",
            explain(&why)
        ),
    }
}

/// The worktree `target` names, to be removed. A branch and a folder of two different ones
/// name neither: nothing is deleted on a guess.
pub(super) fn removed_folder(target: &str, listed: Vec<Worktree>) -> Result<PathBuf, String> {
    let path = resolved(std::path::absolute(target).map_err(|e| e.to_string())?);
    let worktrees: Vec<(Option<String>, PathBuf)> = listed
        .into_iter()
        .map(|w| (w.branch, resolved(w.folder)))
        .collect();
    let branch = worktrees.iter().find(|w| w.0.as_deref() == Some(target));
    match branch {
        Some((_, folder)) if *folder != path && worktrees.iter().any(|w| w.1 == path) => {
            Err(format!(
                "{target} is the branch of {} and also the folder {}; give the folder of the \
                 one you mean, as a full path or starting with ./",
                folder.display(),
                path.display()
            ))
        }
        Some((_, folder)) => Ok(folder.clone()),
        None => Ok(path),
    }
}

pub(super) fn named(files: &[PathBuf]) -> String {
    let mut named: Vec<String> = files
        .iter()
        .take(MAX_NAMED)
        .map(|f| f.display().to_string())
        .collect();
    if let Some(rest) = files.len().checked_sub(MAX_NAMED).filter(|n| *n > 0) {
        named.push(format!("and {rest} more"));
    }
    named.join(", ")
}

pub(super) fn reason(why: &Kept) -> String {
    match why {
        Kept::Terminal(folder) => format!(
            "a terminal is open in it, or a declared command is queued or running there ({})",
            folder.display()
        ),
        Kept::Detached => "it is on no branch".into(),
        Kept::NoCurrentBranch => "no branch is checked out where you are".into(),
        Kept::Unmerged { branch, into } => {
            format!("its branch {branch} is not merged into {into}")
        }
        Kept::Uncommitted(files) => {
            format!("it has uncommitted or untracked files: {}", named(files))
        }
        Kept::Unwatched(files) => format!(
            "it has files that may hold changes Git was told not to look at: {}",
            named(files)
        ),
        Kept::Repositories(folders) => format!(
            "an ignored folder of it holds a repository of its own: {}",
            named(folders)
        ),
        Kept::Refused(error) => match error {
            RemoveError::Unknown => "it is no worktree of this repository".into(),
            RemoveError::Main => "it is the main worktree".into(),
            RemoveError::Locked => "it is locked".into(),
            RemoveError::Open => "you are in it".into(),
            RemoveError::Holds(other) => {
                format!("another worktree is inside it: {}", other.display())
            }
            RemoveError::Missing => "its folder is gone".into(),
            RemoveError::Unfinished => "a merge, rebase or cherry-pick is unfinished in it".into(),
            RemoveError::Modified(files) => {
                format!("it has uncommitted or untracked files: {}", named(files))
            }
            RemoveError::Unreachable(_) => "nothing else would keep its commits".into(),
            RemoveError::Changed => "it changed while it was being looked at".into(),
            RemoveError::Git(said) => said.clone(),
        },
    }
}
