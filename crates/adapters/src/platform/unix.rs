use std::{
    collections::BTreeMap,
    ffi::{CString, OsStr},
    fs, io,
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command},
};

use tempfile::NamedTempFile;

use super::{Folder, Stamp, absolute};

pub(super) const HOME: &str = "HOME";

pub(super) fn usual_folder(which: Folder) -> Option<PathBuf> {
    let below = match which {
        Folder::Config => ".config",
        Folder::State => ".local/state",
        Folder::Cache => ".cache",
        Folder::Data => ".local/share",
    };
    Some(absolute(HOME)?.join(below))
}

/// A relative path as stored in a file that other systems may read.
pub(crate) fn portable(path: &Path) -> Option<String> {
    path.to_str().map(str::to_owned)
}

/// What Git needs to be told on this system.
pub(crate) const GIT_OPTIONS: [&str; 0] = [];

/// A path as Git or a server wrote it.
pub(crate) fn path_of(bytes: &[u8]) -> PathBuf {
    OsStr::from_bytes(bytes).into()
}

pub(crate) fn mode(meta: &fs::Metadata) -> u32 {
    meta.permissions().mode()
}

fn is_executable(meta: &fs::Metadata) -> bool {
    mode(meta) & 0o111 != 0
}

pub(crate) fn make_executable(path: &Path) -> io::Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}

/// Creates a folder, and those above it, that only the user can enter.
pub(crate) fn create_private_dirs(path: &Path) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
}

/// Creates a folder of the user's configuration, whose files are private by themselves.
pub(crate) fn create_user_dirs(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)
}

/// Its last write and its last change, in seconds and nanoseconds. The change also moves
/// when a file is replaced keeping its date.
pub(crate) fn times(meta: &fs::Metadata) -> io::Result<[i64; 4]> {
    Ok([
        meta.mtime(),
        meta.mtime_nsec(),
        meta.ctime(),
        meta.ctime_nsec(),
    ])
}

/// The change time cannot be set by a program.
pub(crate) fn stamp(file: &fs::File) -> io::Result<Stamp> {
    let meta = file.metadata()?;
    Ok((meta.dev(), meta.ino(), meta.len(), times(&meta)?))
}

/// The program called `name` in `dir`.
pub(crate) fn program_in(dir: &Path, name: &str) -> Option<PathBuf> {
    Some(dir.join(name)).filter(|file| file.is_file())
}

/// Puts each new file in the place of another, which may be running.
pub(crate) fn replace(files: Vec<(NamedTempFile, PathBuf)>) -> io::Result<()> {
    for (new, target) in files {
        new.persist(target).map_err(|e| e.error)?;
    }
    Ok(())
}

/// No installer listed it here.
pub(crate) fn list_version(_: &Path, _: &str) {}

/// Nothing replaced stays behind here.
pub(crate) fn forget_replaced(_: &Path) {}

/// Whether a file that was found may run.
pub(crate) fn runs(file: &Path) -> bool {
    fs::metadata(file).is_ok_and(|meta| is_executable(&meta))
}

/// Whether the folder holds a program called `name`.
pub(crate) fn has_program(dir: &Path, name: &str) -> bool {
    let file = dir.join(name);
    file.is_file() && runs(&file)
}

/// The program called `name`, as it is given to [`super::program`], which looks for it.
pub(crate) fn on_path(name: &str) -> PathBuf {
    name.into()
}

/// The file of a folder that runs when its manifest names `command`.
pub(crate) fn launcher(files: &BTreeMap<String, fs::Metadata>, command: &str) -> Option<String> {
    let runs = is_executable(files.get(command)?);
    runs.then(|| command.to_owned())
}

/// Whether `program` is another name of rustup, which runs what its toolchain has.
pub(crate) fn is_rustup(program: &Path) -> bool {
    fs::canonicalize(program).is_ok_and(|real| real.file_name().is_some_and(|n| n == "rustup"))
}

/// A path as a `file:` URI has it, after the host.
pub(crate) fn uri_path(path: &Path) -> Vec<u8> {
    path.as_os_str().as_bytes().to_vec()
}

/// The path that [`uri_path`] gives.
pub(crate) fn path_of_uri(bytes: &[u8]) -> PathBuf {
    path_of(bytes)
}

/// Makes at `to` the same link that is at `from`.
pub(crate) fn copy_link(from: &Path, to: &Path) -> io::Result<()> {
    symlink(fs::read_link(from)?, to)
}

/// Opens a file without following a link in its last part, nor waiting on a pipe.
pub(crate) fn open_nofollow(path: &Path) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
}

/// A rename that fails when the destination exists, in one step.
pub(crate) fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    let c = |path: &Path| CString::new(path.as_os_str().as_bytes());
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

/// Whether the user may add and remove entries of a folder.
pub(crate) fn is_writable(path: &Path) -> bool {
    let Ok(path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `path` is a valid C string for the whole call.
    unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
}

/// Where the trash keeps an entry, and the file that describes it, from the name it gives it:
/// in the freedesktop layout `info/<name>.trashinfo` describes `files/<name>`.
pub(crate) fn trashed(ticket: &Path) -> Option<(PathBuf, PathBuf)> {
    let trash = ticket.parent()?.parent()?;
    let kept = trash.join("files").join(ticket.file_stem()?);
    Some((kept, ticket.into()))
}

/// A program of `spawn_group`.
pub(crate) type Leader = Child;

/// Starts a program at the head of a group of its own, so `kill_group` reaches what it starts.
pub(crate) fn spawn_group(command: &mut Command) -> io::Result<Leader> {
    command.process_group(0).spawn()
}

/// Kills a child of `spawn_group`, not reaped yet, with its group.
pub(crate) fn kill_group(child: &Leader) {
    // SAFETY: The child leads its own group and is not reaped yet, so the id is its own.
    unsafe {
        libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
    }
}
