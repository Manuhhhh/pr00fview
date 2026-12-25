//! Git status with the index and the working tree kept apart. Reading writes to neither;
//! the writes are in `write`.
#[path = "git_history.rs"]
mod history;
#[path = "git_publish.rs"]
mod publish;
#[path = "git_worktree.rs"]
mod worktree;
#[path = "git_write.rs"]
mod write;
use crate::navigation::{
    MAX_SEARCH_BYTES, Project, ensure_repository, git, output, path_of, raw, records,
    refuse_filters,
};
use pr00fview_core::ports::{
    git::{
        Commit, CommitFiles, Compared, Entry, GitRead, Group, History, Proposal, Query, Sides,
        Status, WriteError,
    },
    navigation::Navigation,
};
use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    process::Command,
};

pub(crate) use publish::github as publishing_repository;

fn diff(root: &Path, group: Group) -> Command {
    let mut cmd = git(root);
    cmd.args([
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        // Never looks inside a submodule, whose own configuration could run a program.
        "--ignore-submodules=dirty",
        "--relative",
        "--find-renames",
        // Whatever `diff.submodule` says: a diff inside one runs the programs it configures.
        "--submodule=short",
    ]);
    if group == Group::Staged {
        // Works before the first commit too: the index against the empty tree.
        cmd.arg("--cached");
    }
    cmd
}

/// Added and removed lines of every tracked change of a `diff` command, by current path.
fn counts(mut cmd: Command) -> io::Result<HashMap<PathBuf, (u32, u32)>> {
    let out = raw(cmd.args(["--numstat", "-z"]))?;
    let mut fields = records(&out);
    let mut counts = HashMap::new();
    while let Some(record) = fields.next() {
        let mut parts = record.splitn(3, |b| *b == b'\t');
        let (Some(added), Some(removed), Some(mut path)) =
            (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if path.is_empty() {
            // A rename: the old and the new path follow as their own fields.
            fields.next();
            path = fields.next().unwrap_or_default();
        }
        let number = |digits| std::str::from_utf8(digits).ok()?.parse().ok();
        // A binary file reports `-`.
        if let (Some(added), Some(removed)) = (number(added), number(removed)) {
            counts.insert(path_of(path), (added, removed));
        }
    }
    Ok(counts)
}

fn new_file_lines(root: &Path, path: &Path) -> Option<(u32, u32)> {
    let size = root.join(path).symlink_metadata().ok()?.len();
    if size > MAX_SEARCH_BYTES {
        return None;
    }
    let text = Project.read(root, path).ok()?;
    Some((text.lines().count().try_into().ok()?, 0))
}

/// Whether the working file is a regular text file small enough to compare.
fn working_text(root: &Path, path: &Path) -> bool {
    root.join(path)
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= MAX_SEARCH_BYTES)
        && Project.read(root, path).is_ok()
}

/// The text of a blob, or `None` when it is not one to compare. Blobs are read as stored:
/// no filter or text conversion runs.
fn blob(root: &Path, id: &str) -> io::Result<Option<String>> {
    // The side that does not exist.
    if id.bytes().all(|b| b == b'0') {
        return Ok(Some(String::new()));
    }
    let size = output(git(root).args(["cat-file", "-s", id]))?;
    if size
        .trim()
        .parse()
        .map_or(true, |n: u64| n > MAX_SEARCH_BYTES)
    {
        return Ok(None);
    }
    let out = git(root).args(["cat-file", "blob", id]).output()?;
    if !out.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        ));
    }
    Ok(String::from_utf8(out.stdout)
        .ok()
        .filter(|text| !text.contains('\0')))
}

/// The two sides `cmd`, a `diff` command, compares. `stored` when the new one is a blob
/// rather than the working file.
fn tracked_sides(
    root: &Path,
    mut cmd: Command,
    stored: bool,
    entry: &Entry,
) -> io::Result<Option<Sides>> {
    cmd.args(["--raw", "--no-abbrev", "-z", "--"]);
    cmd.args(&entry.old_path);
    cmd.arg(&entry.path);
    let out = raw(&mut cmd)?;
    let mut fields = records(&out);
    while let Some(record) = fields.next() {
        // `:<mode> <mode> <id> <id> <status>`, then the path, twice for a rename.
        let Ok(record) = std::str::from_utf8(record) else {
            break;
        };
        let parts: Vec<&str> = record.trim_start_matches(':').split(' ').collect();
        let [old_mode, new_mode, old_id, new_id, status] = parts[..] else {
            break;
        };
        let mut path = fields.next();
        if status.starts_with(['R', 'C']) {
            path = fields.next();
        }
        if path.map(path_of).as_ref() != Some(&entry.path) {
            continue;
        }
        // A submodule or a link is not a text.
        let text = |mode: &str| matches!(mode, "000000" | "100644" | "100755");
        if !text(old_mode) || !text(new_mode) {
            return Ok(None);
        }
        let Some(old) = blob(root, old_id)? else {
            return Ok(None);
        };
        let new = if new_mode == "000000" {
            Some(String::new())
        } else if stored {
            match blob(root, new_id)? {
                Some(new) => Some(new),
                None => return Ok(None),
            }
        } else if working_text(root, &entry.path) {
            None
        } else {
            return Ok(None);
        };
        let modes = (old_mode != new_mode && old_mode != "000000" && new_mode != "000000")
            .then(|| (old_mode.to_owned(), new_mode.to_owned()));
        return Ok(Some(Sides { old, new, modes }));
    }
    Ok(None)
}

/// Where `root` is inside its repository: empty, or a path ending in a slash.
pub(crate) fn repository_prefix(root: &Path) -> io::Result<Vec<u8>> {
    let mut prefix = raw(git(root)
        .env("LC_ALL", "C")
        .args(["rev-parse", "--show-prefix"]))
    .or_else(|error| ensure_repository(root).and(Err(error)))?;
    if prefix.last() == Some(&b'\n') {
        prefix.pop();
    }
    Ok(prefix)
}

impl GitRead for Project {
    fn status(&self, root: &Path) -> io::Result<Status> {
        // Porcelain paths start at the repository root, not at the workspace.
        let prefix = repository_prefix(root)?;
        refuse_filters(root)?;
        let relative = |path: &[u8]| path_of(path.strip_prefix(&prefix[..]).unwrap_or(path));
        let out = raw(git(root).args([
            "status",
            "--porcelain=v2",
            "-z",
            "--branch",
            "--untracked-files=all",
            "--ignore-submodules=dirty",
            "--renames",
            "--",
            ".",
        ]))?;
        let mut branch = None;
        let mut head = None;
        let mut entries = Vec::new();
        let mut add = |group, path: PathBuf, old_path, status| {
            entries.push(Entry {
                group,
                path,
                old_path,
                status,
                lines: None,
            })
        };
        let mut fields = records(&out);
        let space = |b: &u8| *b == b' ';
        while let Some(record) = fields.next() {
            let mut halves = record.splitn(2, space);
            let (Some(kind), Some(rest)) = (halves.next(), halves.next()) else {
                continue;
            };
            match kind {
                b"#" => {
                    let header = String::from_utf8_lossy(rest);
                    if let Some(name) = header.strip_prefix("branch.head ") {
                        branch = (name != "(detached)").then(|| name.to_owned());
                    } else if let Some(id) = header.strip_prefix("branch.oid ") {
                        head = (id != "(initial)").then(|| id.to_owned());
                    }
                }
                b"?" => add(Group::Untracked, relative(rest), None, '?'),
                b"u" => {
                    if let Some(path) = rest.splitn(10, space).nth(9) {
                        add(Group::Conflict, relative(path), None, 'U');
                    }
                }
                b"1" | b"2" => {
                    let parts = if kind == b"1" { 8 } else { 9 };
                    let Some(path) = rest.splitn(parts, space).nth(parts - 1) else {
                        continue;
                    };
                    // A rename or copy is followed by the path it came from.
                    let old = (kind == b"2")
                        .then(|| fields.next().map(relative))
                        .flatten();
                    let mut letters = rest.iter().map(|b| char::from(*b));
                    for (group, letter) in [
                        (Group::Staged, letters.next()),
                        (Group::Unstaged, letters.next()),
                    ] {
                        if let Some(letter) = letter.filter(|c| *c != '.') {
                            let old = old.clone().filter(|_| matches!(letter, 'R' | 'C'));
                            add(group, relative(path), old, letter);
                        }
                    }
                }
                _ => {}
            }
        }
        let lines = |group| match entries.iter().any(|e| e.group == group) {
            true => counts(diff(root, group)),
            false => Ok(HashMap::new()),
        };
        let (staged, unstaged) = (lines(Group::Staged)?, lines(Group::Unstaged)?);
        for entry in &mut entries {
            entry.lines = match entry.group {
                Group::Staged => staged.get(&entry.path).copied(),
                Group::Unstaged => unstaged.get(&entry.path).copied(),
                Group::Untracked => new_file_lines(root, &entry.path),
                Group::Conflict | Group::Committed => None,
            };
        }
        entries.sort_by(|a, b| (a.group, &a.path).cmp(&(b.group, &b.path)));
        let outside = write::outside(root, &prefix)?;
        let revision = write::revision(root, head, &entries)?;
        let upstream = branch.as_deref().and_then(|b| publish::upstream(root, b));
        Ok(Status {
            branch,
            entries,
            outside,
            revision,
            upstream,
        })
    }

    fn patch(&self, root: &Path, entry: &Entry) -> io::Result<String> {
        if entry.group == Group::Untracked {
            let text = self.read(root, &entry.path)?;
            return Ok(text.lines().map(|l| format!("+{l}\n")).collect());
        }
        refuse_filters(root)?;
        let mut cmd = diff(root, entry.group);
        cmd.args(["--patch", "--"]);
        // Both sides of a rename, or Git shows the new one as added.
        cmd.args(&entry.old_path);
        cmd.arg(&entry.path);
        // A file in another encoding is still worth showing.
        Ok(String::from_utf8_lossy(&raw(&mut cmd)?).into_owned())
    }

    fn sides(&self, root: &Path, entry: &Entry) -> io::Result<Option<Sides>> {
        match entry.group {
            Group::Conflict => Ok(None),
            Group::Untracked => Ok(working_text(root, &entry.path).then(|| Sides {
                old: String::new(),
                new: None,
                modes: None,
            })),
            group => {
                refuse_filters(root)?;
                tracked_sides(root, diff(root, group), group == Group::Staged, entry)
            }
        }
    }

    fn committed(&self, root: &Path, path: &Path) -> io::Result<Option<String>> {
        let out = raw(git(root).args(["ls-tree", "-z", "HEAD", "--"]).arg(path))?;
        // `<mode> <type> <id>`, a tab and the path.
        let Some(record) = records(&out).next() else {
            return Ok(None);
        };
        let facts = record.split(|b| *b == b'\t').next().unwrap_or_default();
        let facts = String::from_utf8_lossy(facts);
        match facts.split(' ').collect::<Vec<_>>()[..] {
            ["100644" | "100755", "blob", id] => blob(root, id)?.map(Some),
            _ => None,
        }
        .ok_or_else(|| io::Error::other("Not a text to compare"))
    }

    fn history(&self, root: &Path, query: &Query) -> io::Result<History> {
        history::history(root, query)
    }

    fn show(&self, root: &Path, sha: &str) -> io::Result<Commit> {
        history::show(root, sha)
    }

    fn commit_files(&self, root: &Path, compared: &Compared) -> io::Result<CommitFiles> {
        history::files(root, compared)
    }

    fn commit_patch(&self, root: &Path, compared: &Compared, entry: &Entry) -> io::Result<String> {
        let mut cmd = history::between(root, compared)?;
        cmd.args(["--patch", "--"]);
        cmd.args(&entry.old_path);
        cmd.arg(&entry.path);
        Ok(String::from_utf8_lossy(&raw(&mut cmd)?).into_owned())
    }

    fn commit_sides(
        &self,
        root: &Path,
        compared: &Compared,
        entry: &Entry,
    ) -> io::Result<Option<Sides>> {
        tracked_sides(root, history::between(root, compared)?, true, entry)
    }

    fn proposal(
        &self,
        root: &Path,
        base: &str,
        head: &str,
        limit: usize,
    ) -> io::Result<Option<Proposal>> {
        history::proposal(root, base, head, limit)
    }
}
