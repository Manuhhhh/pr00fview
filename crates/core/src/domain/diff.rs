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
        ".pr00fview",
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatchKind {
    /// What describes the files: names, modes, renames. Never a change of a line.
    Header,
    /// The `@@` line that says where the lines below are.
    Hunk,
    Context,
    Added,
    Removed,
}

/// One line of a patch as written, with its line number in each file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchLine {
    pub kind: PatchKind,
    pub old: Option<usize>,
    pub new: Option<usize>,
    pub text: String,
}

/// Every line of a patch, to show it as it is where no comparison is possible. Reads the
/// combined patch of a conflict too, numbering its old side from the first parent.
pub fn patch_view(patch: &str) -> Vec<PatchLine> {
    let mut header = patch.starts_with("diff ");
    let (mut old, mut new, mut parents) = (1, 1, 1);
    patch
        .lines()
        .map(|raw| {
            let line = |kind, old, new| PatchLine {
                kind,
                old,
                new,
                text: raw.to_string(),
            };
            if raw.starts_with("diff ") {
                header = true;
            } else if raw.starts_with("@@") {
                header = false;
                parents = raw.chars().take_while(|&c| c == '@').count() - 1;
                let mut ranges = raw.trim_start_matches(['@', ' ']).split(' ');
                old = start(ranges.next());
                new = start(ranges.nth(parents - 1));
                return line(PatchKind::Hunk, None, None);
            }
            // `\ No newline at end of file` is not a line of either file.
            if header || raw.starts_with('\\') {
                return line(PatchKind::Header, None, None);
            }
            let signs = &raw.as_bytes()[..parents.min(raw.len())];
            let (added, removed) = (signs.contains(&b'+'), signs.contains(&b'-'));
            let in_first = match signs.first() {
                Some(b'-') => true,
                Some(b'+') => false,
                _ => !removed,
            };
            let kind = match (added, removed) {
                (true, _) => PatchKind::Added,
                (false, true) => PatchKind::Removed,
                _ => PatchKind::Context,
            };
            let numbers = (in_first.then_some(old), (!removed).then_some(new));
            old += usize::from(in_first);
            new += usize::from(!removed);
            line(kind, numbers.0, numbers.1)
        })
        .collect()
}
