//! Where the service listens: a socket in a folder only this user can enter.

use super::Env;
use std::{
    ffi::OsString,
    fs::{self, File, TryLockError},
    io,
    os::unix::{
        fs::{DirBuilderExt, MetadataExt},
        net::UnixListener,
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command},
};

pub use std::os::unix::net::UnixStream as Stream;

/// Where the service answers.
pub type Address = PathBuf;

fn user() -> u32 {
    // SAFETY: `getuid` has no preconditions.
    unsafe { libc::getuid() }
}

/// `$XDG_RUNTIME_DIR/pr00fview`, or a folder of this user under `/tmp` without one.
fn folder(env: &Env) -> PathBuf {
    env.get(&OsString::from("XDG_RUNTIME_DIR"))
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map_or_else(
            || PathBuf::from(format!("/tmp/pr00fview-{}", user())),
            |runtime| runtime.join("pr00fview"),
        )
}

/// Refuses a folder that someone else could have prepared or can enter.
fn private(path: &Path) -> io::Result<()> {
    let found = fs::symlink_metadata(path)?;
    if !found.is_dir() || found.uid() != user() || found.mode() & 0o077 != 0 {
        return Err(io::Error::other(format!(
            "Not a private folder of this user: {}",
            path.display()
        )));
    }
    Ok(())
}

/// The private folder of the service, created when it is missing.
pub fn prepare_folder(env: &Env) -> io::Result<PathBuf> {
    let path = folder(env);
    match fs::DirBuilder::new().mode(0o700).create(&path) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    private(&path)?;
    Ok(path)
}

/// The address of the service, once nobody else could have prepared it.
pub fn prepare(env: &Env) -> io::Result<Address> {
    Ok(prepare_folder(env)?.join("terminals.sock"))
}

pub fn connect(address: &Address) -> io::Result<Stream> {
    Stream::connect(address)
}

pub struct Listener(UnixListener);

impl Listener {
    pub fn accept(&mut self) -> io::Result<Stream> {
        Ok(self.0.accept()?.0)
    }
}

/// The right to be the only service, for as long as it is held.
pub struct Serving {
    socket: PathBuf,
    _lock: File,
}

impl Serving {
    pub fn finish(self) -> io::Result<()> {
        fs::remove_file(self.socket)
    }
}

/// Takes the address of this user, or nothing when another service has it.
pub fn listen(env: &Env) -> io::Result<Option<(Listener, Serving)>> {
    let folder = prepare_folder(env)?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder.join("service.lock"))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(None),
        Err(TryLockError::Error(e)) => return Err(e),
    }
    let socket = prepare(env)?;
    // Left behind by a service that did not exit cleanly; the lock proves it is gone.
    let _ = fs::remove_file(&socket);
    let listener = Listener(UnixListener::bind(&socket)?);
    let serving = Serving {
        socket,
        _lock: lock,
    };
    Ok(Some((listener, serving)))
}

/// Starts a program in its own session, so closing the window or its terminal spares it.
pub fn spawn_apart(command: &mut Command, _: &Env) -> io::Result<Child> {
    command.current_dir("/");
    // SAFETY: `setsid` is async-signal-safe.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command.spawn()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn runtime(path: &Path) -> Env {
        Env::from([("XDG_RUNTIME_DIR".into(), path.into())])
    }

    #[test]
    fn the_folder_is_private_and_a_looser_or_borrowed_one_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let made = prepare_folder(&runtime(root.path())).unwrap();
        assert_eq!(fs::metadata(&made).unwrap().mode() & 0o777, 0o700);
        assert_eq!(prepare_folder(&runtime(root.path())).unwrap(), made);

        fs::set_permissions(&made, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(prepare_folder(&runtime(root.path())).is_err());

        fs::remove_dir(&made).unwrap();
        std::os::unix::fs::symlink(root.path(), &made).unwrap();
        assert!(prepare_folder(&runtime(root.path())).is_err());
    }

    #[test]
    fn without_a_runtime_folder_the_path_stays_short_and_per_user() {
        assert_eq!(
            folder(&Env::new()),
            PathBuf::from(format!("/tmp/pr00fview-{}", user()))
        );
    }
}
