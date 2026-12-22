//! Where the service listens: a socket in a folder only this user can enter.

use std::{
    collections::HashMap,
    ffi::OsString,
    fs, io,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
};

/// The environment the service is found and started with.
pub type Env = HashMap<OsString, OsString>;

/// Shells must not believe they run inside an enclosing Herdr.
pub fn shell_env(env: &Env) -> Env {
    env.iter()
        .filter(|(name, _)| !name.to_string_lossy().starts_with("HERDR_"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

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
pub fn prepare(env: &Env) -> io::Result<PathBuf> {
    let path = folder(env);
    match fs::DirBuilder::new().mode(0o700).create(&path) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    private(&path)?;
    Ok(path)
}

pub fn socket(folder: &Path) -> PathBuf {
    folder.join("terminals.sock")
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
        let made = prepare(&runtime(root.path())).unwrap();
        assert_eq!(fs::metadata(&made).unwrap().mode() & 0o777, 0o700);
        assert_eq!(prepare(&runtime(root.path())).unwrap(), made);

        fs::set_permissions(&made, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(prepare(&runtime(root.path())).is_err());

        fs::remove_dir(&made).unwrap();
        std::os::unix::fs::symlink(root.path(), &made).unwrap();
        assert!(prepare(&runtime(root.path())).is_err());
    }

    #[test]
    fn without_a_runtime_folder_the_path_stays_short_and_per_user() {
        assert_eq!(
            folder(&Env::new()),
            PathBuf::from(format!("/tmp/pr00fview-{}", user()))
        );
    }

    #[test]
    fn shells_never_inherit_an_enclosing_herdr() {
        let env = Env::from([
            ("HERDR_PANE".into(), "1".into()),
            ("HOME".into(), "/h".into()),
        ]);
        assert_eq!(shell_env(&env), Env::from([("HOME".into(), "/h".into())]));
    }
}
