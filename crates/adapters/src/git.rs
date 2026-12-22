//! Git status with the index and the working tree kept apart. Never writes to either.
use crate::navigation::{
    MAX_SEARCH_BYTES, Project, ensure_repository, git, output, refuse_filters,
};
use proofview_core::ports::{
    git::{Entry, GitRead, Group, Status},
    navigation::Navigation,
};
use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    process::Command,
};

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
    ]);
    if group == Group::Staged {
        // Works before the first commit too: the index against the empty tree.
        cmd.arg("--cached");
    }
    cmd
}

/// Added and removed lines of every tracked change of `group`, by current path.
fn counts(root: &Path, group: Group) -> io::Result<HashMap<PathBuf, (u32, u32)>> {
    let out = output(diff(root, group).args(["--numstat", "-z"]))?;
    let mut fields = out.split_terminator('\0');
    let mut counts = HashMap::new();
    while let Some(record) = fields.next() {
        let mut parts = record.splitn(3, '\t');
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
        // A binary file reports `-`.
        if let (Ok(added), Ok(removed)) = (added.parse(), removed.parse()) {
            counts.insert(PathBuf::from(path), (added, removed));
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

impl GitRead for Project {
    fn status(&self, root: &Path) -> io::Result<Status> {
        ensure_repository(root)?;
        refuse_filters(root)?;
        // Porcelain paths start at the repository root, not at the workspace.
        let prefix = output(git(root).args(["rev-parse", "--show-prefix"]))?;
        let prefix = prefix.trim_end_matches(['\n', '\r']);
        let relative = |path: &str| PathBuf::from(path.strip_prefix(prefix).unwrap_or(path));
        let out = output(git(root).args([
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
        let mut fields = out.split_terminator('\0');
        while let Some(record) = fields.next() {
            match record.split_once(' ') {
                Some(("#", header)) => {
                    if let Some(name) = header.strip_prefix("branch.head ") {
                        branch = (name != "(detached)").then(|| name.to_owned());
                    }
                }
                Some(("?", path)) => add(Group::Untracked, relative(path), None, '?'),
                Some(("u", rest)) => {
                    if let Some(path) = rest.splitn(10, ' ').nth(9) {
                        add(Group::Conflict, relative(path), None, 'U');
                    }
                }
                Some((kind @ ("1" | "2"), rest)) => {
                    let parts = if kind == "1" { 8 } else { 9 };
                    let Some(path) = rest.splitn(parts, ' ').nth(parts - 1) else {
                        continue;
                    };
                    // A rename or copy is followed by the path it came from.
                    let old = (kind == "2").then(|| fields.next().map(relative)).flatten();
                    let mut letters = rest.chars();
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
        let staged = counts(root, Group::Staged)?;
        let unstaged = counts(root, Group::Unstaged)?;
        for entry in &mut entries {
            entry.lines = match entry.group {
                Group::Staged => staged.get(&entry.path).copied(),
                Group::Unstaged => unstaged.get(&entry.path).copied(),
                Group::Untracked => new_file_lines(root, &entry.path),
                Group::Conflict => None,
            };
        }
        entries.sort_by(|a, b| (a.group, &a.path).cmp(&(b.group, &b.path)));
        Ok(Status { branch, entries })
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
        output(&mut cmd)
    }
}
