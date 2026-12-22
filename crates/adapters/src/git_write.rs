//! Staging and committing. Only these run on the user's explicit action.
use super::*;
use proofview_core::ports::git::{GitWrite, Revision, WriteError};
use std::{
    collections::BTreeMap,
    hash::{DefaultHasher, Hash, Hasher},
    io::Write,
    process::Stdio,
    sync::{Mutex, PoisonError},
};

/// One write of this process at a time; Git's own lock covers other processes.
static WRITING: Mutex<()> = Mutex::new(());
/// Files hashed per process.
const BATCH: usize = 200;

/// A command that may write. Unlike reads it keeps the user's hooks, for `commit`.
fn writer(root: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(root)
        .stdin(Stdio::null())
        // Nothing can answer a prompt here.
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "--no-pager",
            "--literal-pathspecs",
            "-c",
            "core.fsmonitor=false",
        ]);
    cmd
}

/// Staged paths that are not under `prefix`, from the repository root.
pub(super) fn outside(root: &Path, prefix: &str) -> io::Result<Vec<PathBuf>> {
    if prefix.is_empty() {
        return Ok(Vec::new());
    }
    let out = output(git(root).args([
        "diff",
        "--cached",
        "--name-only",
        "--no-renames",
        "--ignore-submodules=dirty",
        "-z",
    ]))?;
    Ok(out
        .split_terminator('\0')
        .filter(|path| !path.starts_with(prefix))
        .map(PathBuf::from)
        .collect())
}

fn head(root: &Path) -> io::Result<Option<String>> {
    let out = git(root)
        .args(["rev-parse", "-q", "--verify", "HEAD"])
        .output()?;
    Ok(out
        .status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned()))
}

fn index(root: &Path) -> io::Result<u64> {
    // Listed from the top: the index is the whole repository's, not the folder's.
    let top = output(git(root).args(["rev-parse", "--show-toplevel"]))?;
    let top = PathBuf::from(top.trim_end_matches(['\n', '\r']));
    let listing = output(git(&top).args(["ls-files", "--stage", "-z"]))?;
    let mut hasher = DefaultHasher::new();
    listing.hash(&mut hasher);
    Ok(hasher.finish())
}

#[cfg(unix)]
fn mode(metadata: &std::fs::Metadata) -> u32 {
    std::os::unix::fs::PermissionsExt::mode(&metadata.permissions())
}

#[cfg(not(unix))]
fn mode(_: &std::fs::Metadata) -> u32 {
    0
}

/// What each working file holds now: a blob id and its mode, a link's target, or nothing.
fn fingerprints(root: &Path, paths: &[&Path]) -> io::Result<BTreeMap<PathBuf, String>> {
    let mut all = BTreeMap::new();
    let mut files = Vec::new();
    for &path in paths {
        match root.join(path).symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                all.insert(path.to_owned(), "gone".to_owned());
            }
            Err(e) => return Err(e),
            Ok(m) if m.is_symlink() => {
                let target = std::fs::read_link(root.join(path))?;
                all.insert(path.to_owned(), format!("link {}", target.display()));
            }
            // Hashing a huge file on every read would stall: its size and time stand for it.
            Ok(m) if m.is_file() && m.len() > MAX_SEARCH_BYTES => {
                let stamp = format!("{} {:?} {:o}", m.len(), m.modified()?, mode(&m));
                all.insert(path.to_owned(), stamp);
            }
            Ok(m) if m.is_file() => files.push((path, mode(&m))),
            // A submodule or a nested repository.
            Ok(_) => {}
        }
    }
    for batch in files.chunks(BATCH) {
        let mut cmd = git(root);
        cmd.args(["hash-object", "--no-filters", "--"]);
        cmd.args(batch.iter().map(|f| f.0));
        let out = output(&mut cmd)?;
        for ((path, mode), id) in batch.iter().zip(out.lines()) {
            all.insert(path.to_path_buf(), format!("{id} {mode:o}"));
        }
    }
    Ok(all)
}

pub(super) fn revision(root: &Path, entries: &[Entry]) -> io::Result<Revision> {
    let working: Vec<&Path> = entries
        .iter()
        .filter(|e| matches!(e.group, Group::Unstaged | Group::Untracked))
        .map(|e| e.path.as_path())
        .collect();
    Ok(Revision {
        head: head(root)?,
        index: index(root)?,
        files: fingerprints(root, &working)?,
    })
}

fn failed(error: io::Error) -> WriteError {
    WriteError::Git(error.to_string())
}

/// Branch, HEAD and index are still the ones shown.
fn unchanged(root: &Path, seen: &Status) -> Result<(), WriteError> {
    let branch = git(root)
        .args(["symbolic-ref", "-q", "--short", "HEAD"])
        .output()
        .map_err(failed)?;
    let branch = branch
        .status
        .success()
        .then(|| String::from_utf8_lossy(&branch.stdout).trim().to_owned());
    let same = branch == seen.branch
        && head(root).map_err(failed)? == seen.revision.head
        && index(root).map_err(failed)? == seen.revision.index;
    same.then_some(()).ok_or(WriteError::Changed)
}

fn run(cmd: &mut Command) -> Result<(), WriteError> {
    output(cmd).map(drop).map_err(failed)
}

fn paths_of(entries: &[Entry]) -> impl Iterator<Item = &PathBuf> {
    // Both sides of a rename.
    entries
        .iter()
        .flat_map(|e| e.old_path.iter().chain([&e.path]))
}

fn unfinished(root: &Path) -> io::Result<bool> {
    for name in [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "rebase-merge",
        "rebase-apply",
    ] {
        let path = output(git(root).args(["rev-parse", "--git-path", name]))?;
        if root.join(path.trim_end_matches(['\n', '\r'])).exists() {
            return Ok(true);
        }
    }
    Ok(false)
}

impl GitWrite for Project {
    fn stage(&self, root: &Path, seen: &Status, entries: &[Entry]) -> Result<(), WriteError> {
        let _one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
        refuse_filters(root).map_err(failed)?;
        unchanged(root, seen)?;
        if entries.iter().any(|e| e.group == Group::Conflict) {
            return Err(WriteError::Unfinished);
        }
        let paths: Vec<&Path> = entries.iter().map(|e| e.path.as_path()).collect();
        let now = fingerprints(root, &paths).map_err(failed)?;
        if paths
            .iter()
            .any(|&p| now.get(p) != seen.revision.files.get(p))
        {
            return Err(WriteError::Changed);
        }
        if entries.is_empty() {
            return Ok(());
        }
        let mut cmd = writer(root);
        cmd.args(["-c", "core.hooksPath=/dev/null", "add", "-A", "--"]);
        cmd.args(paths_of(entries));
        run(&mut cmd)
    }

    fn unstage(&self, root: &Path, seen: &Status, entries: &[Entry]) -> Result<(), WriteError> {
        let _one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
        refuse_filters(root).map_err(failed)?;
        unchanged(root, seen)?;
        if entries.is_empty() {
            return Ok(());
        }
        let mut cmd = writer(root);
        cmd.args(["-c", "core.hooksPath=/dev/null", "reset", "-q", "--"]);
        cmd.args(paths_of(entries));
        run(&mut cmd)
    }

    fn commit(&self, root: &Path, seen: &Status, message: &str) -> Result<String, WriteError> {
        let _one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
        if message.trim().is_empty() {
            return Err(WriteError::EmptyMessage);
        }
        refuse_filters(root).map_err(failed)?;
        unchanged(root, seen)?;
        let conflicts = seen.entries.iter().any(|e| e.group == Group::Conflict);
        if conflicts || unfinished(root).map_err(failed)? {
            return Err(WriteError::Unfinished);
        }
        if seen.outside.is_empty() && !seen.entries.iter().any(|e| e.group == Group::Staged) {
            return Err(WriteError::NothingStaged);
        }
        let mut child = writer(root)
            .args(["commit", "-q", "-F", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(failed)?;
        // Dropped after writing, so Git sees the end of the message.
        let sent = child
            .stdin
            .take()
            .map_or(Ok(()), |mut input| input.write_all(message.as_bytes()));
        let out = child.wait_with_output().map_err(failed)?;
        sent.map_err(failed)?;
        if !out.status.success() {
            let said = [out.stderr, out.stdout].concat();
            return Err(WriteError::Git(
                String::from_utf8_lossy(&said).trim().to_owned(),
            ));
        }
        head(root)
            .map_err(failed)?
            .ok_or_else(|| WriteError::Git("the commit was not created".into()))
    }
}
