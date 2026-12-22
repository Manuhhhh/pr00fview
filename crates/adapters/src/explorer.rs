//! The explorer's file operations on the local filesystem, with the freedesktop trash.
use std::{
    ffi::CString,
    ffi::OsString,
    fs, io,
    io::Read,
    os::unix::fs::MetadataExt,
    os::unix::{
        ffi::OsStrExt,
        fs::{OpenOptionsExt, symlink},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use proofview_core::{
    domain::explorer::{Done, Inverse, check_name, copy_name, is_inside},
    ports::explorer::{Explorer, Failure},
};

use crate::sha256::{Sha256, sha256_hex};

/// Names tried before giving up on a free copy name.
const COPIES: usize = 1000;

#[derive(Debug, Clone, Copy, Default)]
pub struct LocalExplorer;

impl From<Error> for Failure {
    fn from(Error(error): Error) -> Self {
        match error.kind() {
            io::ErrorKind::AlreadyExists => Failure::Taken,
            io::ErrorKind::NotFound => Failure::Missing,
            _ => Failure::Io(error.to_string()),
        }
    }
}

struct Error(io::Error);

fn io_failure(error: io::Error) -> Failure {
    Error(error).into()
}

/// The real folder `path` below `root`, walking down without following any link.
fn real_folder(root: &Path, path: &Path) -> Result<PathBuf, Failure> {
    let mut full = root.canonicalize().map_err(io_failure)?;
    if path.as_os_str().is_empty() {
        return Ok(full);
    }
    if !is_inside(path) {
        return Err(Failure::Outside);
    }
    for part in path.components() {
        full.push(part);
        let meta = fs::symlink_metadata(&full).map_err(io_failure)?;
        if meta.is_symlink() {
            return Err(Failure::Outside);
        }
        if !meta.is_dir() {
            return Err(Failure::Missing);
        }
    }
    Ok(full)
}

/// The entry `path` itself, which may be a link; only its folders must be real.
fn entry(root: &Path, path: &Path) -> Result<PathBuf, Failure> {
    if !is_inside(path) {
        return Err(Failure::Outside);
    }
    let parent = path.parent().unwrap_or(Path::new(""));
    let name = path.file_name().ok_or(Failure::Outside)?;
    Ok(real_folder(root, parent)?.join(name))
}

fn existing(root: &Path, path: &Path) -> Result<(PathBuf, fs::Metadata), Failure> {
    let full = entry(root, path)?;
    let meta = fs::symlink_metadata(&full).map_err(io_failure)?;
    Ok((full, meta))
}

/// A rename that fails when the destination exists, in one step.
fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    let c = |path: &Path| std::ffi::CString::new(path.as_os_str().as_bytes());
    let (from, to) = (c(from)?, c(to)?);
    // SAFETY: both arguments are NUL-terminated strings that outlive the call.
    #[cfg(target_os = "linux")]
    let status = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    // SAFETY: as above.
    #[cfg(target_os = "macos")]
    let status = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Digest of an entry and everything below it. Links are read, never followed.
fn stamp(path: &Path) -> io::Result<String> {
    let mut hash = Sha256::new();
    digest(path, Path::new(""), &mut hash)?;
    Ok(hash.finalize_hex())
}

fn digest(path: &Path, inside: &Path, hash: &mut Sha256) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    let mut field = |kind: u8, content: &[u8]| {
        hash.update(&[kind]);
        hash.update(sha256_hex(inside.as_os_str().as_bytes()).as_bytes());
        hash.update(sha256_hex(content).as_bytes());
    };
    if meta.is_symlink() {
        field(b'l', fs::read_link(path)?.as_os_str().as_bytes());
    } else if meta.is_dir() {
        field(b'd', b"");
        for name in names(path)? {
            digest(&path.join(&name), &inside.join(&name), hash)?;
        }
    } else if meta.is_file() {
        let mut content = Vec::new();
        open_nofollow(path)?.read_to_end(&mut content)?;
        field(b'f', &content);
    } else {
        field(b's', b"");
    }
    Ok(())
}

fn names(dir: &Path) -> io::Result<Vec<OsString>> {
    let mut names = fs::read_dir(dir)?
        .map(|entry| entry.map(|e| e.file_name()))
        .collect::<io::Result<Vec<_>>>()?;
    names.sort();
    Ok(names)
}

fn open_nofollow(path: &Path) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
}

/// Copies an entry to a path that must not exist. Links are copied as links. Folders stay
/// writable: their permissions are returned, deepest first, to be applied once in place.
fn copy_tree(from: &Path, to: &Path) -> io::Result<Vec<(PathBuf, fs::Permissions)>> {
    fn copy(
        from: &Path,
        to: &Path,
        below: &Path,
        folders: &mut Vec<(PathBuf, fs::Permissions)>,
    ) -> io::Result<()> {
        let meta = fs::symlink_metadata(from)?;
        if meta.is_symlink() {
            symlink(fs::read_link(from)?, to)
        } else if meta.is_dir() {
            fs::create_dir(to)?;
            for name in names(from)? {
                copy(
                    &from.join(&name),
                    &to.join(&name),
                    &below.join(&name),
                    folders,
                )?;
            }
            folders.push((below.into(), meta.permissions()));
            Ok(())
        } else if meta.is_file() {
            let mut source = open_nofollow(from)?;
            let mut target = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(to)?;
            io::copy(&mut source, &mut target)?;
            target.set_permissions(meta.permissions())
        } else {
            Err(io::Error::other("not a file, folder or link"))
        }
    }
    let mut folders = Vec::new();
    copy(from, to, Path::new(""), &mut folders)?;
    Ok(folders)
}

fn apply_permissions(at: &Path, folders: &[(PathBuf, fs::Permissions)]) -> io::Result<()> {
    folders.iter().try_for_each(|(below, permissions)| {
        let folder = if below.as_os_str().is_empty() {
            at.to_path_buf()
        } else {
            at.join(below)
        };
        fs::set_permissions(folder, permissions.clone())
    })
}

/// Whether `full` is, or holds, a folder whose entries cannot be removed.
fn holds_locked_folder(full: &Path) -> bool {
    if !fs::symlink_metadata(full).is_ok_and(|meta| meta.is_dir()) {
        return false;
    }
    let Ok(path) = CString::new(full.as_os_str().as_bytes()) else {
        return true;
    };
    // SAFETY: `path` is a valid C string for the whole call.
    if unsafe { libc::access(path.as_ptr(), libc::W_OK) } != 0 {
        return true;
    }
    names(full).is_ok_and(|all| all.iter().any(|name| holds_locked_folder(&full.join(name))))
}

/// The filesystem the home trash is, or will be, on.
fn home_trash() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))
}

/// On another filesystem the trash may copy and then remove. A locked folder stops the
/// removal half way, leaving files neither in place nor restorable.
fn would_half_delete(full: &Path, trash: &Path) -> bool {
    let device = |path: &Path| {
        path.ancestors()
            .find_map(|a| fs::symlink_metadata(a).ok())
            .map(|meta| meta.dev())
    };
    device(full) != device(trash) && holds_locked_folder(full)
}

/// Sends the entry to the trash and returns the name of the entry it made there.
fn send_to_trash(full: &Path) -> Result<String, Failure> {
    let ids = || -> Option<Vec<(OsString, PathBuf)>> {
        let items = trash::os_limited::list().ok()?;
        Some(
            items
                .into_iter()
                .map(|item| (item.id.clone(), item.original_path()))
                .collect(),
        )
    };
    if home_trash().is_none_or(|trash| would_half_delete(full, &trash)) {
        return Err(Failure::NoTrash(
            "it holds a read-only folder on another disk, which cannot be moved safely".into(),
        ));
    }
    let before = ids();
    trash::delete(full).map_err(|e| Failure::NoTrash(e.to_string()))?;
    let (Some(before), Some(after)) = (before, ids()) else {
        return Ok(String::new());
    };
    let mut new = after
        .into_iter()
        .filter(|item| item.1 == full && !before.iter().any(|old| old.0 == item.0));
    Ok(match (new.next(), new.next()) {
        (Some((id, _)), None) => id.into_string().unwrap_or_default(),
        _ => String::new(),
    })
}

fn restore(full: &Path, content: &str, ticket: &str) -> Result<(), Failure> {
    if fs::symlink_metadata(full).is_ok() {
        return Err(Failure::Taken);
    }
    trash::os_limited::list()
        .map_err(|e| Failure::NoTrash(e.to_string()))?
        .into_iter()
        .find(|item| item.id == *ticket && item.original_path() == full)
        .ok_or(Failure::NoEntry)?;
    // The freedesktop layout: `info/<name>.trashinfo` describes `files/<name>`.
    let info = Path::new(ticket);
    let stored = info
        .parent()
        .and_then(Path::parent)
        .zip(info.file_stem())
        .map(|(trash, name)| trash.join("files").join(name))
        .ok_or(Failure::NoEntry)?;
    if stamp(&stored).map_err(io_failure)? != content {
        return Err(Failure::Changed);
    }
    match rename_noreplace(&stored, full) {
        Ok(()) => {
            // Only the description of an entry that is no longer in the trash.
            let _ = fs::remove_file(info);
            Ok(())
        }
        // The trash is on another filesystem: copy back and leave the trashed one there.
        Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
            let folder = full.parent().ok_or(Failure::Outside)?;
            let name = full.file_name().ok_or(Failure::Outside)?;
            let staging = tempfile::Builder::new()
                .prefix(".proofview-copy-")
                .tempdir_in(folder)
                .map_err(io_failure)?;
            let staged = staging.path().join(name);
            let folders = copy_tree(&stored, &staged).map_err(io_failure)?;
            rename_noreplace(&staged, full).map_err(taken)?;
            apply_permissions(full, &folders).map_err(io_failure)
        }
        Err(e) => Err(taken(e)),
    }
}

fn taken(error: io::Error) -> Failure {
    if error.kind() == io::ErrorKind::AlreadyExists {
        Failure::Taken
    } else {
        io_failure(error)
    }
}

/// Collects the folders below `dir` that hold no file; true when `dir` holds none.
fn hollow(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> bool {
    let Ok(entries) = fs::read_dir(root.join(dir)) else {
        return false;
    };
    let mut empty = true;
    for entry in entries {
        let Ok(entry) = entry else { return false };
        let name = entry.file_name();
        let skipped = name.as_bytes().starts_with(b".") || name == "target";
        if entry.file_type().is_ok_and(|t| t.is_dir()) && !skipped && name != "node_modules" {
            let path = dir.join(name);
            if hollow(root, &path, out) {
                out.push(path);
            } else {
                empty = false;
            }
        } else {
            empty = false;
        }
    }
    empty
}

/// The paths Git ignores; none outside a repository.
fn ignored(root: &Path, paths: &[PathBuf]) -> Vec<PathBuf> {
    let input: Vec<u8> = paths
        .iter()
        .flat_map(|p| p.as_os_str().as_bytes().iter().copied().chain([0]))
        .collect();
    let run = || -> io::Result<Vec<u8>> {
        let mut list = tempfile::tempfile()?;
        io::Write::write_all(&mut list, &input)?;
        io::Seek::rewind(&mut list)?;
        Ok(Command::new("git")
            .current_dir(root)
            .args([
                "-c",
                "core.fsmonitor=false",
                "check-ignore",
                "-z",
                "--stdin",
            ])
            .stdin(Stdio::from(list))
            .output()?
            .stdout)
    };
    run()
        .unwrap_or_default()
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(|path| std::ffi::OsStr::from_bytes(path).into())
        .collect()
}

impl Explorer for LocalExplorer {
    fn empty_folders(&self, root: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        hollow(root, Path::new(""), &mut found);
        if !found.is_empty() {
            let skip = ignored(root, &found);
            found.retain(|path| !skip.contains(path));
        }
        found
    }

    fn folder(&self, root: &Path, path: &Path) -> Result<PathBuf, Failure> {
        real_folder(root, path)
    }

    fn create(&self, root: &Path, path: &Path, folder: bool) -> Result<Done, Failure> {
        let full = entry(root, path)?;
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_none_or(|n| check_name(n).is_err())
        {
            return Err(Failure::Outside);
        }
        if folder {
            fs::create_dir(&full).map_err(io_failure)?;
        } else {
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&full)
                .map_err(io_failure)?;
        }
        Ok(Done::Created {
            path: path.into(),
            folder,
            stamp: stamp(&full).map_err(io_failure)?,
        })
    }

    fn relocate(&self, root: &Path, from: &Path, to: &Path) -> Result<Done, Failure> {
        let (source, _) = existing(root, from)?;
        let target = entry(root, to)?;
        if to != from && to.starts_with(from) {
            return Err(Failure::IntoItself);
        }
        rename_noreplace(&source, &target).map_err(io_failure)?;
        Ok(Done::Moved {
            from: from.into(),
            to: to.into(),
        })
    }

    fn move_into(&self, root: &Path, from: &Path, into: &Path) -> Result<Done, Failure> {
        let (source, meta) = existing(root, from)?;
        real_folder(root, into)?;
        if meta.is_dir() && into.starts_with(from) {
            return Err(Failure::IntoItself);
        }
        let name = source.file_name().ok_or(Failure::Outside)?;
        for attempt in 0..COPIES {
            let to = into.join(copy_name(name, meta.is_dir(), attempt));
            match self.relocate(root, from, &to) {
                Err(Failure::Taken) => {}
                done => return done,
            }
        }
        Err(Failure::Taken)
    }

    fn copy(&self, root: &Path, source: &Path, into: &Path) -> Result<Done, Failure> {
        let (from, meta) = existing(root, source)?;
        let folder = real_folder(root, into)?;
        if meta.is_dir() && into.starts_with(source) {
            return Err(Failure::IntoItself);
        }
        let name = from.file_name().ok_or(Failure::Outside)?;
        // Built aside, then renamed into place: a failure leaves no half copy behind.
        let staging = tempfile::Builder::new()
            .prefix(".proofview-copy-")
            .tempdir_in(&folder)
            .map_err(io_failure)?;
        let staged = staging.path().join(name);
        let folders = copy_tree(&from, &staged).map_err(io_failure)?;
        for attempt in 0..COPIES {
            let free = copy_name(name, meta.is_dir(), attempt);
            match rename_noreplace(&staged, &folder.join(&free)) {
                Ok(()) => {
                    let placed = folder.join(&free);
                    apply_permissions(&placed, &folders).map_err(io_failure)?;
                    // Unreadable content only means this copy cannot be undone.
                    return Ok(Done::Copied {
                        path: into.join(free),
                        stamp: stamp(&placed).unwrap_or_default(),
                    });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(io_failure(e)),
            }
        }
        Err(Failure::Taken)
    }

    fn trash(&self, root: &Path, path: &Path) -> Result<Done, Failure> {
        let (full, _) = existing(root, path)?;
        // An unreadable entry can still be trashed; it just cannot be restored from here.
        let content = stamp(&full).unwrap_or_default();
        let ticket = send_to_trash(&full)?;
        Ok(Done::Deleted {
            path: path.into(),
            stamp: content,
            ticket,
        })
    }

    fn undo(&self, root: &Path, done: &Done) -> Result<(), Failure> {
        match done.inverse() {
            Inverse::MoveBack { from, to } => self.relocate(root, from, to).map(drop),
            Inverse::TrashIfUnchanged {
                path,
                stamp: content,
            } => {
                let (full, _) = existing(root, path)?;
                if stamp(&full).map_err(io_failure)? != content {
                    return Err(Failure::Changed);
                }
                send_to_trash(&full).map(drop)
            }
            Inverse::Restore {
                path,
                stamp: content,
                ticket,
            } => {
                if ticket.is_empty() {
                    return Err(Failure::NoEntry);
                }
                restore(&entry(root, path)?, content, ticket)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_locked_folder_is_never_trashed_across_filesystems() {
        let folder = tempfile::tempdir().unwrap();
        let tree = folder.path().join("tree");
        fs::create_dir_all(tree.join("ro")).unwrap();
        fs::write(tree.join("ro/f"), "x").unwrap();
        // `/proc` is always another filesystem.
        let elsewhere = Path::new("/proc");
        assert!(!would_half_delete(&tree, elsewhere));
        let mode = |m| fs::set_permissions(tree.join("ro"), fs::Permissions::from_mode(m));
        mode(0o555).unwrap();
        let across = would_half_delete(&tree, elsewhere);
        let within = would_half_delete(&tree, folder.path());
        mode(0o755).unwrap();
        assert!(across);
        assert!(!within);
    }
}
