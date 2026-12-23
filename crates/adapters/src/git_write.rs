//! Staging and committing. Only these run on the user's explicit action.
use super::*;
use pr00fview_core::domain::compare::{align, runs, splice};
use pr00fview_core::ports::git::{Block, GitWrite, Revision, WriteError};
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
pub(super) fn writer(root: &Path) -> Command {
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
pub(super) fn outside(root: &Path, prefix: &[u8]) -> io::Result<Vec<PathBuf>> {
    if prefix.is_empty() {
        return Ok(Vec::new());
    }
    let out = raw(git(root).args([
        "diff",
        "--cached",
        "--name-only",
        "--no-renames",
        // Whatever `diff.relative` says: the ones outside are the point.
        "--no-relative",
        "--ignore-submodules=dirty",
        "-z",
    ]))?;
    Ok(records(&out)
        .filter(|path| !path.starts_with(prefix))
        .map(path_of)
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

fn top(root: &Path) -> io::Result<PathBuf> {
    let top = output(git(root).args(["rev-parse", "--show-toplevel"]))?;
    Ok(PathBuf::from(top.trim_end_matches(['\n', '\r'])))
}

fn index(root: &Path) -> io::Result<u64> {
    // Listed from the top: the index is the whole repository's, not the folder's.
    let top = top(root)?;
    let listing = raw(git(&top).args(["ls-files", "--stage", "-z"]))?;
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
            // A file may now stand where one of its folders was.
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                all.insert(path.to_owned(), "gone".to_owned());
            }
            Err(e) => return Err(e),
            Ok(m) if m.is_symlink() => {
                let target = std::fs::read_link(root.join(path))?;
                all.insert(path.to_owned(), format!("link {}", target.display()));
            }
            // Its size and time stand for it.
            // Neither a huge file nor one that cannot be opened is hashed.
            Ok(m)
                if m.is_file()
                    && (m.len() > MAX_SEARCH_BYTES
                        || std::fs::File::open(root.join(path)).is_err()) =>
            {
                let stamp = format!("{} {:?} {:o}", m.len(), m.modified()?, mode(&m));
                all.insert(path.to_owned(), stamp);
            }
            Ok(m) if m.is_file() => files.push((path, mode(&m))),
            // A submodule or a nested repository is staged as the commit it is on.
            Ok(_) if root.join(path).join(".git").exists() => {
                let commit = head(&root.join(path))?.unwrap_or_default();
                all.insert(path.to_owned(), format!("repository {commit}"));
            }
            Ok(_) => {
                all.insert(path.to_owned(), "folder".to_owned());
            }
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

pub(super) fn revision(
    root: &Path,
    head: Option<String>,
    entries: &[Entry],
) -> io::Result<Revision> {
    let working: Vec<&Path> = entries
        .iter()
        .filter(|e| matches!(e.group, Group::Unstaged | Group::Untracked))
        .map(|e| e.path.as_path())
        .collect();
    Ok(Revision {
        head,
        index: index(root)?,
        files: fingerprints(root, &working)?,
    })
}

fn failed(error: io::Error) -> WriteError {
    WriteError::Git(error.to_string())
}

/// Branch and HEAD are still the ones shown.
pub(super) fn same_commit(root: &Path, seen: &Status) -> Result<(), WriteError> {
    let branch = git(root)
        // The full name: a tag named like the branch makes the short one ambiguous.
        .args(["symbolic-ref", "-q", "HEAD"])
        .output()
        .map_err(failed)?;
    let branch = branch.status.success().then(|| {
        let full = String::from_utf8_lossy(&branch.stdout);
        let full = full.trim();
        full.strip_prefix("refs/heads/").unwrap_or(full).to_owned()
    });
    let same = branch == seen.branch && head(root).map_err(failed)? == seen.revision.head;
    same.then_some(()).ok_or(WriteError::Changed)
}

/// Also the index is still the one shown.
fn unchanged(root: &Path, seen: &Status) -> Result<(), WriteError> {
    same_commit(root, seen)?;
    let same = index(root).map_err(failed)? == seen.revision.index;
    same.then_some(()).ok_or(WriteError::Changed)
}

fn run(cmd: &mut Command) -> Result<(), WriteError> {
    output(cmd).map(drop).map_err(failed)
}

fn paths_of(entries: &[Entry]) -> impl Iterator<Item = &PathBuf> {
    // Both sides of a rename; the source of a copy is a change of its own.
    entries.iter().flat_map(|e| {
        let from = e.old_path.iter().filter(|_| e.status == 'R');
        from.chain([&e.path])
    })
}

/// Updates the index at exactly `paths`. Unlike `add`, it takes no folder's contents and
/// does not refuse a tracked file that is also ignored.
fn update_index(root: &Path, how: &[&str], paths: &[&Path]) -> Result<(), WriteError> {
    if paths.is_empty() {
        return Ok(());
    }
    let mut input = Vec::new();
    for path in paths {
        // A nested repository is listed with a trailing separator, which is not accepted.
        let path: PathBuf = path.components().collect();
        input.extend_from_slice(path.as_os_str().as_encoded_bytes());
        input.push(0);
    }
    let mut cmd = writer(root);
    cmd.args(["-c", "core.hooksPath=/dev/null", "update-index"]);
    cmd.args(how).args(["-z", "--stdin"]);
    feed(&mut cmd, &input).map(drop)
}

/// Runs `cmd` with `input` and returns its answer, or everything it said when it fails.
fn feed(cmd: &mut Command, input: &[u8]) -> Result<Vec<u8>, WriteError> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    // Dropped after writing, so Git sees the end of the input.
    let sent = child
        .stdin
        .take()
        .map_or(Ok(()), |mut pipe| pipe.write_all(input));
    let out = child.wait_with_output().map_err(failed)?;
    if !out.status.success() {
        let said = [out.stderr, out.stdout].concat();
        return Err(WriteError::Git(
            String::from_utf8_lossy(&said).trim().to_owned(),
        ));
    }
    sent.map(|()| out.stdout).map_err(failed)
}

/// Stores `text` as it is and returns its id.
fn store(top: &Path, text: &str) -> Result<String, WriteError> {
    let mut cmd = writer(top);
    cmd.args(["hash-object", "-w", "--stdin", "--no-filters"]);
    let id = feed(&mut cmd, text.as_bytes())?;
    Ok(String::from_utf8_lossy(&id).trim().to_owned())
}

/// The text the index would hold for `path` after staging the whole file. Git converts line
/// endings according to what the index already holds, so the file is added to a copy of it.
fn as_added(root: &Path, top: &Path, path: &str) -> Result<String, WriteError> {
    let index = output(git(top).args(["rev-parse", "--git-path", "index"])).map_err(failed)?;
    let index = top.join(index.trim_end_matches(['\n', '\r']));
    let scratch = tempfile::tempdir().map_err(failed)?;
    let copy = scratch.path().join("index");
    std::fs::copy(&index, &copy).map_err(failed)?;
    // Git rereads a file saved as late as the index was written: the copy keeps that time.
    let written = std::fs::metadata(&index)
        .and_then(|m| m.modified())
        .map_err(failed)?;
    std::fs::File::options()
        .write(true)
        .open(&copy)
        .and_then(|file| file.set_modified(written))
        .map_err(failed)?;
    let mut cmd = writer(top);
    cmd.env("GIT_INDEX_FILE", &copy);
    cmd.args(["-c", "core.hooksPath=/dev/null", "update-index", "--add"]);
    run(cmd.args(["--", path]))?;
    let mut cmd = writer(top);
    cmd.env("GIT_INDEX_FILE", &copy);
    let listed = output(cmd.args(["ls-files", "--stage", "-z", "--", path])).map_err(failed)?;
    let id = listed.split(' ').nth(1).ok_or(WriteError::Changed)?;
    let stored = blob(root, id).map_err(failed)?;
    stored.ok_or(WriteError::Changed)
}

/// Moves one block between the index and the other side of `entry`, when it is one that
/// can be moved in `part`s. Only the index entry of that file is replaced.
fn move_block(
    root: &Path,
    seen: &Status,
    entry: &Entry,
    block: &Block,
    part: bool,
) -> Result<(), WriteError> {
    let _one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    refuse_filters(root).map_err(failed)?;
    unchanged(root, seen)?;
    if !part {
        return Err(WriteError::Changed);
    }
    // Blocks are cut from the stored text, which such a filter replaces with something else.
    let mut attribute = git(root);
    attribute.args(["check-attr", "-z", "filter", "--"]);
    let attribute = raw(attribute.arg(&entry.path)).map_err(failed)?;
    if !matches!(records(&attribute).nth(2), Some(b"unspecified" | b"unset")) {
        return Err(WriteError::Git(
            "a Git filter converts this file: stage it whole".into(),
        ));
    }
    // Read as the comparison read them: a text, neither a link nor a submodule.
    let sides = Project.sides(root, entry).map_err(failed)?;
    let sides = sides.ok_or(WriteError::Changed)?;
    let staging = sides.new.is_none();
    let new = match sides.new {
        Some(new) => new,
        None => {
            let now = fingerprints(root, &[&entry.path]).map_err(failed)?;
            if now.get(&entry.path) != seen.revision.files.get(&entry.path) {
                return Err(WriteError::Changed);
            }
            Project.read(root, &entry.path).map_err(failed)?
        }
    };
    let run = &block.run;
    if sides.old != block.old || new != block.new || !runs(&align(&sides.old, &new)).contains(run) {
        return Err(WriteError::Changed);
    }
    // `<tag> <mode> <id> <stage>\t<path from the top>`.
    let mut cmd = writer(root);
    cmd.args(["ls-files", "-v", "--stage", "--full-name", "-z", "--"]);
    let listed = output(cmd.arg(&entry.path)).map_err(failed)?;
    let (tag, mode, path) = listed
        .split_terminator('\0')
        .next()
        .and_then(|record| {
            let (about, path) = record.split_once('\t')?;
            let mut about = about.split(' ');
            Some((about.next()?.chars().next()?, about.next()?, path))
        })
        .ok_or(WriteError::Changed)?;
    let top = top(root).map_err(failed)?;
    let text = if staging {
        // The saved file as staging all of it would store it, so that only the block's
        // lines are converted and the other lines of the index keep their bytes.
        let stored = as_added(root, &top, path)?;
        if stored.split('\n').count() != new.split('\n').count() {
            return Err(WriteError::Changed);
        }
        splice(&sides.old, &stored, run.old.clone(), run.new.clone())
    } else {
        splice(&new, &sides.old, run.new.clone(), run.old.clone())
    };
    let id = store(&top, &text)?;
    let mut cmd = writer(&top);
    cmd.args(["-c", "core.hooksPath=/dev/null", "update-index"]);
    cmd.args(["-z", "--index-info"]);
    feed(&mut cmd, format!("{mode} {id}\t{path}\0").as_bytes())?;
    // The new entry starts without the flags the user had set on the old one.
    let kept = [
        (tag.is_ascii_lowercase(), "--assume-unchanged"),
        (tag.eq_ignore_ascii_case(&'S'), "--skip-worktree"),
    ];
    for (_, flag) in kept.iter().filter(|(set, _)| *set) {
        update_index(&top, &[flag], &[Path::new(path)])?;
    }
    Ok(())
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
        let mut removed = Vec::new();
        let mut present = Vec::new();
        for entry in entries {
            let from = entry.old_path.iter().filter(|_| entry.status == 'R');
            removed.extend(from.map(PathBuf::as_path));
            match entry.status {
                // Also when a folder took its place.
                'D' => removed.push(&entry.path),
                _ => present.push(entry.path.as_path()),
            }
        }
        update_index(root, &["--force-remove"], &removed)?;
        update_index(root, &["--add", "--remove"], &present)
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

    fn stage_block(
        &self,
        root: &Path,
        seen: &Status,
        entry: &Entry,
        block: &Block,
    ) -> Result<(), WriteError> {
        // An addition or a deletion is one block: the whole file is staged instead.
        let part = entry.group == Group::Unstaged && entry.status == 'M';
        move_block(root, seen, entry, block, part)
    }

    fn unstage_block(
        &self,
        root: &Path,
        seen: &Status,
        entry: &Entry,
        block: &Block,
    ) -> Result<(), WriteError> {
        let part = entry.group == Group::Staged && matches!(entry.status, 'M' | 'R');
        move_block(root, seen, entry, block, part)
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
        let mut cmd = writer(root);
        cmd.args(["commit", "-q", "-F", "-"]);
        feed(&mut cmd, message.as_bytes())?;
        head(root)
            .map_err(failed)?
            .ok_or_else(|| WriteError::Git("the commit was not created".into()))
    }

    fn publish(&self, root: &Path, seen: &Status) -> Result<(), WriteError> {
        publish::publish(root, seen)
    }

    fn create_branch(&self, root: &Path, seen: &Status, name: &str) -> Result<(), WriteError> {
        let _one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
        // Switching can run a configured filter on the way.
        refuse_filters(root).map_err(failed)?;
        if unfinished(root).map_err(failed)? {
            return Err(WriteError::Unfinished);
        }
        publish::create_branch(root, seen, name)
    }

    fn fetch(&self, root: &Path, remote: &str, branch: &str) -> Result<(), WriteError> {
        publish::fetch(root, remote, branch)
    }

    fn remote_head(
        &self,
        root: &Path,
        remote: &str,
        branch: &str,
    ) -> Result<Option<String>, WriteError> {
        publish::remote_head(root, remote, branch)
    }
}
