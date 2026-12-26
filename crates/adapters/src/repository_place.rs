//! Which repository a folder is a worktree of, told from the files alone: Git is not run in a
//! folder to learn whether to trust it. Strict: anything that does not add up is no
//! repository, and what was approved there stays with that folder only.
use crate::platform;
use pr00fview_core::domain::commands::Place;
use std::{
    fs,
    path::{Path, PathBuf},
};

/// The path written in `file`, relative to `base` when it is not absolute.
fn pointer(file: &Path, prefix: &str, base: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(file).ok()?;
    let path = text.trim_end_matches(['\n', '\r']).strip_prefix(prefix)?;
    platform::real_path(&base.join(path)).ok()
}

/// What the worktrees of the repository of the worktree `root` share. A `.git` file only
/// counts when the repository it names points back at it: a folder cannot claim by itself to
/// be a worktree of a repository.
fn shared(root: &Path) -> Option<PathBuf> {
    let git = root.join(".git");
    let kind = fs::symlink_metadata(&git).ok()?.file_type();
    let common = if kind.is_dir() {
        if git.join("commondir").exists() {
            return None;
        }
        platform::real_path(&git).ok()?
    } else if kind.is_file() {
        let own = pointer(&git, "gitdir: ", root)?;
        let back = pointer(&own.join("gitdir"), "", &own)?;
        if back != platform::real_path(&git).ok()? {
            return None;
        }
        let common = pointer(&own.join("commondir"), "", &own)?;
        if own.parent()? != common.join("worktrees") {
            return None;
        }
        common
    } else {
        return None;
    };
    common.join("HEAD").is_file().then_some(common)
}

/// Where `folder`, as resolved, is in a repository: the nearest worktree that holds it.
pub(crate) fn place(folder: &Path) -> Option<Place> {
    let folder = platform::real_path(folder).ok()?;
    let root = folder
        .ancestors()
        .find(|at| fs::symlink_metadata(at.join(".git")).is_ok())?;
    Some(Place {
        repository: shared(root)?,
        within: folder.strip_prefix(root).ok()?.to_path_buf(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn git(folder: &Path, arguments: &[&str]) {
        let done = Command::new("git")
            .arg("-C")
            .arg(folder)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(["-c", "core.hooksPath=/nowhere"])
            .args(arguments)
            .env_remove("GIT_DIR")
            .output()
            .unwrap();
        assert!(done.status.success(), "{done:?}");
    }

    fn repository(root: &Path) -> PathBuf {
        let main = root.join("main");
        fs::create_dir_all(main.join("sub")).unwrap();
        git(&main, &["init", "-q"]);
        git(&main, &["commit", "-q", "--allow-empty", "-m", "first"]);
        main
    }

    #[test]
    fn every_worktree_of_a_repository_is_the_same_place() {
        let root = tempfile::tempdir().unwrap();
        let main = repository(root.path());
        git(&main, &["worktree", "add", "-q", "../other", "-b", "other"]);
        let other = root.path().join("other");
        fs::create_dir(other.join("sub")).unwrap();
        let at = place(&main).unwrap();
        assert_eq!(place(&other), Some(at.clone()));
        let sub = place(&other.join("sub")).unwrap();
        assert_eq!(place(&main.join("sub")), Some(sub.clone()));
        assert_eq!(sub.repository, at.repository);
        assert_ne!(sub.within, at.within);
    }

    #[test]
    fn what_only_looks_like_a_worktree_of_it_is_not() {
        let root = tempfile::tempdir().unwrap();
        let main = repository(root.path());
        git(&main, &["worktree", "add", "-q", "../other", "-b", "other"]);
        let at = place(&main).unwrap();
        let fake = root.path().join("fake");
        fs::create_dir(&fake).unwrap();
        // Names the repository or a worktree of it, which do not point back.
        for named in [main.join(".git"), main.join(".git/worktrees/other")] {
            fs::write(fake.join(".git"), format!("gitdir: {}\n", named.display())).unwrap();
            assert_eq!(place(&fake), None, "{named:?}");
        }
        // Its own metadata, outside the repository, that says it shares it.
        let own = root.path().join("own");
        fs::create_dir(&own).unwrap();
        let common = main.join(".git");
        fs::write(own.join("commondir"), format!("{}\n", common.display())).unwrap();
        fs::write(
            own.join("gitdir"),
            format!("{}\n", fake.join(".git").display()),
        )
        .unwrap();
        fs::write(fake.join(".git"), format!("gitdir: {}\n", own.display())).unwrap();
        assert_eq!(place(&fake), None);
        // A link to its .git, and a repository of its own inside it.
        fs::remove_file(fake.join(".git")).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&common, fake.join(".git")).unwrap();
            assert_eq!(place(&fake), None);
        }
        let inner = repository(&main);
        assert_ne!(place(&inner).unwrap().repository, at.repository);
        assert_eq!(place(root.path()), None);
    }
}
