//! Pending parts of the port: odd/tasks/windows-support.md.
use std::{
    fs, io,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    process::{Child, Command},
};

fn unsupported<T>(what: &str) -> io::Result<T> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        format!("{what} is not available on Windows yet"),
    ))
}

/// A path as Git or a server wrote it: in UTF-8.
pub(crate) fn path_of(bytes: &[u8]) -> PathBuf {
    String::from_utf8_lossy(bytes).into_owned().into()
}

/// Files have no mode here.
pub(crate) fn mode(_: &fs::Metadata) -> u32 {
    0
}

/// No program of an extension is accepted yet.
pub(crate) fn is_executable(_: &fs::Metadata) -> bool {
    false
}

/// The name of a file says whether it runs.
pub(crate) fn make_executable(_: &Path) -> io::Result<()> {
    Ok(())
}

pub(crate) fn create_private_dirs(_: &Path) -> io::Result<()> {
    unsupported("a private folder")
}

/// There is no change time to notice a file replaced keeping its date.
pub(crate) fn times(_: &fs::Metadata) -> io::Result<[i64; 4]> {
    unsupported("the change time of a file")
}

/// Its dates, in place of a number: enough to notice another file, not to prove the same.
pub(crate) fn identity(meta: &fs::Metadata) -> (u64, u64) {
    (meta.creation_time(), meta.last_write_time())
}

pub(crate) fn symlink(_: impl AsRef<Path>, _: impl AsRef<Path>) -> io::Result<()> {
    unsupported("copying a link")
}

pub(crate) fn open_nofollow(_: &Path) -> io::Result<fs::File> {
    unsupported("copying a file")
}

pub(crate) fn rename_noreplace(_: &Path, _: &Path) -> io::Result<()> {
    unsupported("moving a file")
}

pub(crate) fn is_writable(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| !meta.permissions().readonly())
}

/// Without a group, what the program starts would outlive it.
pub(crate) fn spawn_group(_: &mut Command) -> io::Result<Child> {
    unsupported("running a program that stays open")
}

/// `spawn_group` starts nothing yet.
pub(crate) fn kill_group(_: &Child) {}
