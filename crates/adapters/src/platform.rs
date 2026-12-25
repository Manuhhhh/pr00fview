//! What each system does its own way. Whatever a system cannot do yet is refused with
//! `Unsupported`, never done by halves.
use std::{
    env,
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    process::{Child, Command},
    thread,
    time::Duration,
};

use pr00fview_core::domain::files::plain;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub(crate) use unix::*;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::*;

/// The user's folders for what a program keeps.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Folder {
    Config,
    State,
    Cache,
    Data,
}

/// A folder of the user: the one an absolute `XDG_*` names, or the usual one of the system.
pub(crate) fn folder(which: Folder) -> Option<PathBuf> {
    let variable = match which {
        Folder::Config => "XDG_CONFIG_HOME",
        Folder::State => "XDG_STATE_HOME",
        Folder::Cache => "XDG_CACHE_HOME",
        Folder::Data => "XDG_DATA_HOME",
    };
    absolute(variable).or_else(|| usual_folder(which))
}

fn absolute(variable: &str) -> Option<PathBuf> {
    env::var_os(variable)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

/// A program run on the user's behalf. On Windows each one would open a console of its own, and a
/// batch file would look for its tools first in the folder it runs in: the one of a project.
pub(crate) fn program(name: impl AsRef<OsStr>) -> Command {
    #[cfg_attr(unix, allow(unused_mut))]
    let mut command = Command::new(name);
    #[cfg(windows)]
    quiet_and_safe(&mut command);
    command
}

/// How often, and how many times, a busy program is tried again: a second in all.
const BUSY: (Duration, u32) = (Duration::from_millis(10), 100);

/// `spawn`, for a script that may have just been written. A `fork` of another thread, to start
/// whatever it starts, copies the descriptor the script was written with until its `exec`, and
/// meanwhile the script cannot be run. That error says nothing ran, so it is tried again.
pub(crate) fn spawn_written(command: &mut Command) -> io::Result<Child> {
    let (pause, tries) = BUSY;
    for _ in 0..tries {
        match command.spawn() {
            Err(e) if e.kind() == io::ErrorKind::ExecutableFileBusy => thread::sleep(pause),
            done => return done,
        }
    }
    command.spawn()
}

/// Which file last had these contents: its device and number, its size, and when its content and
/// the file itself last changed.
pub(crate) type Stamp = (u64, u64, u64, [i64; 4]);

/// The user's own folder, as `~` means it.
pub(crate) fn home() -> Option<PathBuf> {
    env::var_os(HOME).map(PathBuf::from)
}

/// The one name of an existing file or folder, however it was written: links are followed and
/// the case is the one on disk.
pub(crate) fn real_path(path: &Path) -> io::Result<PathBuf> {
    fs::canonicalize(path).map(plain)
}

/// [`real_path`], or the path as given when nothing is there.
pub(crate) fn known_path(path: &Path) -> PathBuf {
    real_path(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A script that cannot be run for as long as the returned file stays open: what a `fork`
    /// of another thread does when it copies the descriptor the script was written with.
    fn busy(dir: &Path) -> (Command, fs::File) {
        let script = dir.join("script.sh");
        fs::write(&script, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let writer = fs::File::options().append(true).open(&script).unwrap();
        (Command::new(script), writer)
    }

    #[test]
    fn a_script_that_is_busy_for_a_moment_is_started() {
        let dir = tempfile::tempdir().unwrap();
        let (mut command, writer) = busy(dir.path());
        let release = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            drop(writer);
        });
        let status = spawn_written(&mut command).unwrap().wait().unwrap();
        assert!(status.success());
        release.join().unwrap();
    }

    #[test]
    fn a_script_that_stays_busy_fails_instead_of_waiting_for_ever() {
        let dir = tempfile::tempdir().unwrap();
        let (mut command, _writer) = busy(dir.path());
        let error = spawn_written(&mut command).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::ExecutableFileBusy);
    }
}
