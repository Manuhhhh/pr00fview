//! Numbered lines of one file's unified diff. Pure rules.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Start of a hunk: lines are skipped before it.
    Gap,
    Context,
    Added,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub kind: Kind,
    /// Line number in the old file for removals, in the new one otherwise; 0 for a gap.
    pub number: usize,
    pub text: String,
}

/// Written by a tool rather than by hand: app data, lockfiles and build output. A review
/// shows these last and folded, still counted.
pub fn is_generated(path: &str) -> bool {
    const FOLDERS: [&str; 6] = [
        ".proofview",
        ".aeneas",
        ".lake",
        "target",
        "node_modules",
        "dist",
    ];
    const NAMES: [&str; 12] = [
        "Cargo.lock",
        "package-lock.json",
        "npm-shrinkwrap.json",
        "yarn.lock",
        "pnpm-lock.yaml",
        "bun.lock",
        "poetry.lock",
        "uv.lock",
        "go.sum",
        "composer.lock",
        "flake.lock",
        "lake-manifest.json",
    ];
    const ENDINGS: [&str; 4] = [".min.js", ".min.css", ".js.map", ".snap"];
    let (folders, name) = path.rsplit_once('/').unwrap_or(("", path));
    folders.split('/').any(|f| FOLDERS.contains(&f))
        || NAMES.contains(&name)
        || ENDINGS.iter().any(|end| name.ends_with(end))
        || name.contains(".generated.")
}

/// `path` in at most `max` characters, dropping folders from its start. The file name is
/// never cut.
pub fn elide(path: &str, max: usize) -> String {
    if path.chars().count() <= max {
        return path.to_string();
    }
    let mut rest = path;
    while let Some((_, shorter)) = rest.split_once('/') {
        rest = shorter;
        // Two more for «…/».
        if rest.chars().count() + 2 <= max || !rest.contains('/') {
            return format!("…/{rest}");
        }
    }
    path.to_string()
}

/// Whether the changes of `folder` belong to something else than the open `project`.
pub fn is_elsewhere(folder: &std::path::Path, project: Option<&std::path::Path>) -> bool {
    project.is_some_and(|project| !folder.starts_with(project))
}

/// How a changed file of `folder` can be opened while `project` is the open one.
#[derive(Debug, PartialEq, Eq)]
pub enum FileOpen {
    /// Inside the project, at this path relative to it.
    Editor(std::path::PathBuf),
    /// The editor only writes inside the open project.
    ReadOnly,
    /// There is nothing left to open.
    Deleted,
}

/// `path` is relative to `folder`.
pub fn open_file(
    folder: &std::path::Path,
    path: &std::path::Path,
    deleted: bool,
    project: Option<&std::path::Path>,
) -> FileOpen {
    if deleted {
        return FileOpen::Deleted;
    }
    let full = folder.join(path);
    project
        .and_then(|project| full.strip_prefix(project).ok())
        .map_or(FileOpen::ReadOnly, |inside| FileOpen::Editor(inside.into()))
}

/// The first line number of a `-7,3` or `+9` hunk range.
fn start(range: Option<&str>) -> usize {
    range
        .and_then(|r| r[1..].split(',').next())
        .and_then(|n| n.parse().ok())
        .unwrap_or(1)
}

/// Reads a `git diff` of one file, or the bare `+` lines of an untracked one.
pub fn parse(patch: &str) -> Vec<Line> {
    let mut header = patch.starts_with("diff ");
    let (mut old, mut new) = (1, 1);
    let mut lines = Vec::new();
    let mut push = |kind, number, text: &str| {
        lines.push(Line {
            kind,
            number,
            text: text.to_string(),
        })
    };
    for raw in patch.lines() {
        if let Some(ranges) = raw.strip_prefix("@@ ") {
            let mut ranges = ranges.split(' ');
            old = start(ranges.next());
            new = start(ranges.next());
            header = false;
            push(Kind::Gap, 0, "");
        } else if header {
        } else if let Some(text) = raw.strip_prefix('+') {
            push(Kind::Added, new, text);
            new += 1;
        } else if let Some(text) = raw.strip_prefix('-') {
            push(Kind::Removed, old, text);
            old += 1;
        } else if let Some(text) = raw.strip_prefix(' ') {
            push(Kind::Context, new, text);
            old += 1;
            new += 1;
        }
    }
    lines
}
