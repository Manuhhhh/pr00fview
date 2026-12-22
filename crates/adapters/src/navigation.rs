//! Workspace browsing never changes a file or the Git index.
use proofview_core::ports::navigation::{Change, Hit, Match, Navigation};
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
};

pub struct Project;

/// Lines listed under one file; its count still covers all of them.
const MAX_LINES_PER_FILE: usize = 200;
pub(crate) const MAX_SEARCH_BYTES: u64 = 2 * 1024 * 1024;

fn checked(root: &Path, path: &Path) -> io::Result<PathBuf> {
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

fn walk(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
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
                walk(root, &path, out)?;
            }
        } else if kind.is_file() && name != ".git" {
            out.push(path);
        }
    }
    Ok(())
}

pub(crate) fn git(root: &Path) -> Command {
    let mut cmd = Command::new("git");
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
        ]);
    cmd
}

pub(crate) fn output(cmd: &mut Command) -> io::Result<String> {
    let out = cmd.output()?;
    if !out.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        ));
    }
    String::from_utf8(out.stdout).map_err(io::Error::other)
}

/// A configured clean/process filter could otherwise run a program on a working-tree file.
pub(crate) fn refuse_filters(root: &Path) -> io::Result<()> {
    let filters = git(root)
        .args(["config", "--get-regexp", r"^filter\..*\.(clean|process)$"])
        .output()?;
    if filters.status.code() != Some(1) {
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
        "--relative",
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

impl Navigation for Project {
    fn files(&self, root: &Path) -> io::Result<Vec<PathBuf>> {
        let mut files = Vec::new();
        if let Ok(list) = output(git(root).args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
            "--",
            ".",
        ])) {
            files.extend(
                list.split_terminator('\0')
                    .map(PathBuf::from)
                    .filter(|p| checked(root, p).is_ok_and(|f| f.is_file())),
            );
        } else {
            walk(root, Path::new(""), &mut files)?;
        }
        files.sort();
        files.dedup();
        Ok(files)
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
        let mut hits = vec![];
        if needle.is_empty() {
            return hits;
        }
        for path in files {
            if root
                .join(path)
                .symlink_metadata()
                .is_ok_and(|m| m.len() > MAX_SEARCH_BYTES)
            {
                continue;
            }
            let Ok(text) = self.read(root, path) else {
                continue;
            };
            let mut lines = vec![];
            let mut count = 0;
            for (row, line) in text.lines().enumerate() {
                let found = line.to_lowercase().matches(&needle).count();
                if found > 0 && lines.len() < MAX_LINES_PER_FILE {
                    lines.push(Match {
                        number: row + 1,
                        snippet: line.trim().chars().take(240).collect(),
                    });
                }
                count += found;
            }
            if count > 0 {
                hits.push(Hit {
                    path: path.clone(),
                    lines,
                    count,
                });
            }
        }
        hits
    }

    fn init(&self, root: &Path) -> io::Result<()> {
        output(git(root).args(["init", "--quiet"])).map(drop)
    }

    fn changes(&self, root: &Path) -> io::Result<Vec<Change>> {
        ensure_repository(root)?;
        let list = output(diff_command(root)?.args(["--name-status", "-z", "--", "."]))?;
        let mut fields = list.split_terminator('\0');
        let mut changes = vec![];
        while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
            changes.push(Change {
                path: path.into(),
                status: status.chars().next().unwrap_or('M'),
            });
        }
        let new = output(git(root).args([
            "ls-files",
            "-z",
            "--others",
            "--exclude-standard",
            "--",
            ".",
        ]))?;
        changes.extend(new.split_terminator('\0').map(|path| Change {
            path: path.into(),
            status: '?',
        }));
        Ok(changes)
    }

    fn diff(&self, root: &Path, change: &Change) -> io::Result<String> {
        if change.status == '?' {
            let text = self.read(root, &change.path)?;
            return Ok(text.lines().map(|l| format!("+{l}\n")).collect());
        }
        output(
            diff_command(root)?
                .args(["--patch", "--"])
                .arg(&change.path),
        )
    }
}
