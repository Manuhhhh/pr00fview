//! Workspace browsing never changes a file or the Git index.
use pr00fview_core::ports::navigation::{Change, Hit, Match, Navigation};

use crate::platform;
pub(crate) use crate::platform::path_of;

use std::{
    collections::HashMap,
    fs, io,
    ops::Range,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
};

pub struct Project;

/// Where `needle`, already lowercased, appears in `line`, as byte ranges of `line`.
fn occurrences(line: &str, needle: &str) -> Vec<Range<usize>> {
    // ASCII is compared in place: copying every line would be most of a search.
    if line.is_ascii() {
        return ascii_occurrences(line.as_bytes(), needle.as_bytes());
    }
    if !line.to_lowercase().contains(needle) {
        return vec![];
    }
    // Lowercasing may change lengths: remember where each lowercased byte came from.
    let mut lower = String::with_capacity(line.len());
    let mut from = Vec::with_capacity(line.len());
    for (at, c) in line.char_indices() {
        for small in c.to_lowercase() {
            from.extend(std::iter::repeat_n(
                (at, at + c.len_utf8()),
                small.len_utf8(),
            ));
            lower.push(small);
        }
    }
    lower
        .match_indices(needle)
        .map(|(start, found)| from[start].0..from[start + found.len() - 1].1)
        .collect()
}

fn ascii_occurrences(line: &[u8], needle: &[u8]) -> Vec<Range<usize>> {
    let mut found = vec![];
    let Some(&first) = needle.first() else {
        return found;
    };
    let other = first.to_ascii_uppercase();
    let mut at = 0;
    while at + needle.len() <= line.len() {
        if (line[at] == first || line[at] == other)
            && line[at..at + needle.len()].eq_ignore_ascii_case(needle)
        {
            found.push(at..at + needle.len());
            at += needle.len();
        } else {
            at += 1;
        }
    }
    found
}

pub(crate) const MAX_SEARCH_BYTES: u64 = 2 * 1024 * 1024;

pub(crate) fn checked(root: &Path, path: &Path) -> io::Result<PathBuf> {
    let mut full = root.to_owned();
    for part in path.components() {
        let Component::Normal(name) = part else {
            return Err(io::Error::other("Ruta fuera del proyecto"));
        };
        full.push(name);
        if full.symlink_metadata()?.is_symlink() {
            return Err(io::Error::other("No se siguen enlaces simbólicos"));
        }
    }
    Ok(full)
}

fn walk(
    root: &Path,
    dir: &Path,
    out: &mut Vec<PathBuf>,
    skipped: &mut Vec<PathBuf>,
) -> io::Result<()> {
    for entry in fs::read_dir(root.join(dir))? {
        let entry = entry?;
        let name = entry.file_name();
        let path = dir.join(&name);
        let kind = entry.file_type()?;
        if kind.is_dir() {
            if !name.as_encoded_bytes().starts_with(b".")
                && name != "target"
                && name != "node_modules"
            {
                walk(root, &path, out, skipped)?;
            } else if name != ".git" && name != OWN {
                skipped.push(path);
            }
        } else if kind.is_file() && name != ".git" && name != OWN {
            out.push(path);
        }
    }
    Ok(())
}

/// Pr00fview's own folder or file in a project: never listed.
const OWN: &str = ".pr00fview";

fn own(path: &Path) -> bool {
    path.components().any(|part| part.as_os_str() == OWN)
}

pub(crate) fn git(root: &Path) -> Command {
    let mut cmd = platform::program("git");
    cmd.current_dir(root)
        .stdin(Stdio::null())
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .args([
            "--no-pager",
            "--literal-pathspecs",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.quotePath=false",
        ])
        .args(platform::GIT_OPTIONS);
    cmd
}

pub(crate) fn output(cmd: &mut Command) -> io::Result<String> {
    String::from_utf8(raw(cmd)?).map_err(io::Error::other)
}

/// What `cmd` printed, byte for byte: a file name need not be UTF-8.
pub(crate) fn raw(cmd: &mut Command) -> io::Result<Vec<u8>> {
    let out = cmd.output()?;
    if !out.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        ));
    }
    Ok(out.stdout)
}

/// The fields of a `-z` listing.
pub(crate) fn records(list: &[u8]) -> impl Iterator<Item = &[u8]> {
    list.split_inclusive(|b| *b == 0)
        .map(|field| field.strip_suffix(b"\0").unwrap_or(field))
}

/// A clean/process filter configured by the repository could otherwise run its program on a
/// working-tree file. One the user or the machine configured, such as Git LFS, is theirs.
/// Git LFS runs in turn the extensions it finds configured, so those are looked at too.
pub(crate) fn refuse_filters(root: &Path) -> io::Result<()> {
    refuse_running(root, "clean|process")
}

/// Also the filters that would run while Git writes working files.
pub(crate) fn refuse_writing_filters(root: &Path) -> io::Result<()> {
    refuse_running(root, "clean|smudge|process")
}

fn refuse_running(root: &Path, kinds: &str) -> io::Result<()> {
    let extensions = r"lfs\.[Ee][Xx][Tt][Ee][Nn][Ss][Ii][Oo][Nn]\..*";
    let filters = git(root)
        .args(["config", "--show-scope", "-z", "--get-regexp"])
        .arg(format!(r"^(filter\..*\.({kinds})|{extensions})$"))
        .output()?;
    let theirs = match filters.status.code() {
        Some(0) => records(&filters.stdout)
            .step_by(2)
            .all(|scope| matches!(scope, b"system" | b"global" | b"command")),
        Some(1) => true,
        _ => false,
    };
    if !theirs {
        return Err(io::Error::other(
            "No se puede comparar sin ejecutar filtros de Git",
        ));
    }
    Ok(())
}

/// Outside a repository `git diff` answers with its whole usage text.
pub(crate) fn ensure_repository(root: &Path) -> io::Result<()> {
    let inside = git(root)
        .env("LC_ALL", "C")
        .args(["rev-parse", "--git-dir"])
        .output()?;
    if String::from_utf8_lossy(&inside.stderr).contains("not a git repository") {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Not a Git repository",
        ));
    }
    Ok(())
}

fn diff_command(root: &Path) -> io::Result<Command> {
    refuse_filters(root)?;
    let mut cmd = git(root);
    cmd.args([
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--no-renames",
        "--ignore-submodules=all",
        // Whatever `diff.submodule` says: a diff inside one runs the programs it configures.
        "--submodule=short",
        "--relative",
        // Whatever `diff.mnemonicPrefix` says: `split_patch` reads them.
        "--src-prefix=a/",
        "--dst-prefix=b/",
    ]);
    if git(root)
        .args(["rev-parse", "--verify", "--quiet", "HEAD"])
        .output()?
        .status
        .success()
    {
        cmd.arg("HEAD");
    } else {
        // Compare the initial index to the empty tree.
        cmd.arg("--cached");
    }
    Ok(cmd)
}

/// The patch of each file in the answer of one `diff` without renames. A name Git had to
/// quote is left out.
fn split_patch(all: &[u8]) -> HashMap<PathBuf, Vec<u8>> {
    let mut patches: HashMap<PathBuf, Vec<u8>> = HashMap::new();
    let mut current = None;
    // Lines of a file always start with a space or a sign, so these are Git's own.
    for line in all.split_inclusive(|b| *b == b'\n') {
        if let Some(names) = line.strip_prefix(b"diff --git ") {
            // `a/<path> b/<path>`, with the same path on both sides.
            let names = names.strip_suffix(b"\n").unwrap_or(names);
            let (old, new) = names.split_at(names.len() / 2);
            current = match (old.strip_prefix(b"a/"), new.strip_prefix(b" b/")) {
                (Some(old), Some(new)) if old == new => Some(path_of(old)),
                _ => None,
            };
        } else if line.starts_with(b"diff ") || line.starts_with(b"* Unmerged path ") {
            current = None;
        }
        if let Some(path) = &current {
            // A file that became a link has two parts.
            match patches.get_mut(path) {
                Some(patch) => patch.extend_from_slice(line),
                None => drop(patches.insert(path.clone(), line.to_vec())),
            }
        }
    }
    patches
}

fn search_file(root: &Path, path: &Path, needle: &str) -> Option<Hit> {
    if root
        .join(path)
        .symlink_metadata()
        .is_ok_and(|m| m.len() > MAX_SEARCH_BYTES)
    {
        return None;
    }
    let text = Project.read(root, path).ok()?;
    let mut matches = vec![];
    for (row, line) in text.lines().enumerate() {
        let found = occurrences(line, needle);
        if found.is_empty() {
            continue;
        }
        let line: Arc<str> = line.into();
        matches.extend(found.into_iter().map(|column| Match {
            number: row + 1,
            column,
            line: line.clone(),
        }));
    }
    (!matches.is_empty()).then(|| Hit {
        path: path.to_owned(),
        matches,
    })
}

impl Navigation for Project {
    fn files(&self, root: &Path) -> io::Result<Vec<PathBuf>> {
        let mut files = Vec::new();
        if let Ok(list) = raw(git(root).args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
            "--",
            ".",
        ])) {
            files.extend(
                records(&list)
                    .map(path_of)
                    .filter(|p| !own(p) && checked(root, p).is_ok_and(|f| f.is_file())),
            );
        } else {
            walk(root, Path::new(""), &mut files, &mut Vec::new())?;
        }
        files.sort();
        files.dedup();
        Ok(files)
    }

    fn hidden(&self, root: &Path) -> Vec<(PathBuf, bool)> {
        let ignored = raw(git(root).args([
            "ls-files",
            "-z",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "--",
            ".",
        ]));
        let mut hidden: Vec<_> = match ignored {
            // Git marks a folder with a trailing slash and does not look inside it.
            Ok(list) => records(&list)
                .map(|p| match p.strip_suffix(b"/") {
                    Some(folder) => (path_of(folder), true),
                    None => (path_of(p), false),
                })
                .collect(),
            Err(_) => {
                let mut skipped = Vec::new();
                // An unreadable folder only leaves out what follows it.
                let _ = walk(root, Path::new(""), &mut Vec::new(), &mut skipped);
                skipped.into_iter().map(|p| (p, true)).collect()
            }
        };
        hidden.retain(|(path, _)| !own(path));
        hidden.sort();
        hidden
    }

    fn folder(&self, root: &Path, path: &Path) -> Vec<(PathBuf, bool)> {
        let Ok(entries) = checked(root, path).and_then(fs::read_dir) else {
            return Vec::new();
        };
        let mut held: Vec<_> = entries
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name() != ".git" && entry.file_name() != OWN)
            .filter_map(|entry| {
                // A link is neither: it could lead out of the workspace.
                let kind = entry.file_type().ok()?;
                (kind.is_dir() || kind.is_file())
                    .then(|| (path.join(entry.file_name()), kind.is_dir()))
            })
            .collect();
        held.sort();
        held
    }

    fn read(&self, root: &Path, path: &Path) -> io::Result<String> {
        let full = checked(root, path)?;
        let meta = full.metadata()?;
        if !meta.is_file() {
            return Err(io::Error::other("Se requiere un archivo regular"));
        }
        let text = fs::read_to_string(full)?;
        if text.contains('\0') {
            return Err(io::Error::other("Archivo binario"));
        }
        Ok(text)
    }

    fn search(&self, root: &Path, files: &[PathBuf], query: &str) -> Vec<Hit> {
        let needle = query.to_lowercase();
        if needle.is_empty() || files.is_empty() {
            return vec![];
        }
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        let share = files.len().div_ceil(threads.min(files.len()));
        // Each thread takes a run of files, so the order given is the order returned.
        std::thread::scope(|scope| {
            let needle = &needle;
            files
                .chunks(share)
                .map(|run| {
                    scope.spawn(move || {
                        run.iter()
                            .filter_map(|path| search_file(root, path, needle))
                            .collect::<Vec<_>>()
                    })
                })
                .collect::<Vec<_>>()
                .into_iter()
                .flat_map(|run| run.join().unwrap_or_default())
                .collect()
        })
    }

    fn init(&self, root: &Path) -> io::Result<()> {
        output(git(root).args(["init", "--quiet"])).map(drop)
    }

    fn changes(&self, root: &Path) -> io::Result<Vec<Change>> {
        ensure_repository(root)?;
        let list = raw(diff_command(root)?.args(["--name-status", "-z", "--", "."]))?;
        let mut fields = records(&list);
        let mut changes = vec![];
        while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
            changes.push(Change {
                path: path_of(path),
                status: status.first().map_or('M', |s| char::from(*s)),
            });
        }
        let new = raw(git(root).args([
            "ls-files",
            "-z",
            "--others",
            "--exclude-standard",
            "--",
            ".",
        ]))?;
        changes.extend(records(&new).map(|path| Change {
            path: path_of(path),
            status: '?',
        }));
        Ok(changes)
    }

    fn diff(&self, root: &Path, change: &Change) -> io::Result<String> {
        if change.status == '?' {
            let text = self.read(root, &change.path)?;
            return Ok(text.lines().map(|l| format!("+{l}\n")).collect());
        }
        // A file in another encoding is still worth showing.
        let patch = raw(diff_command(root)?
            .args(["--patch", "--"])
            .arg(&change.path))?;
        Ok(String::from_utf8_lossy(&patch).into_owned())
    }

    fn diffs(&self, root: &Path, changes: &[Change]) -> Vec<io::Result<String>> {
        // A conflicted file is listed apart from its patch.
        let tracked = |change: &Change| !matches!(change.status, '?' | 'U');
        let mut patches = HashMap::new();
        if changes.iter().filter(|c| tracked(c)).count() > 1
            && let Ok(mut cmd) = diff_command(root)
            && let Ok(all) = raw(cmd.args(["--patch", "--", "."]))
        {
            patches = split_patch(&all);
        }
        changes
            .iter()
            .map(|change| match patches.get(&change.path) {
                Some(patch) if tracked(change) => Ok(String::from_utf8_lossy(patch).into_owned()),
                _ => self.diff(root, change),
            })
            .collect()
    }
}
