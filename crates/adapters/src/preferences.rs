//! Per-user settings live outside the workspace, alongside the extensions directory.
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

use crate::platform::{self, Folder};

/// The absolute per-user configuration directory (`$XDG_CONFIG_HOME`, or
/// `~/.config`, `%APPDATA%` on Windows).
pub(crate) fn config_dir() -> io::Result<PathBuf> {
    platform::folder(Folder::Config)
        .ok_or_else(|| io::Error::other("No user configuration directory"))
}

fn path() -> io::Result<PathBuf> {
    Ok(config_dir()?.join("pr00fview/language"))
}

pub fn language() -> io::Result<String> {
    fs::read_to_string(path()?)
}

pub fn save_language(code: &str) -> io::Result<()> {
    save(&path()?, code)
}

/// A stored preference, as written by [`save_preference`].
pub fn preference(name: &str) -> io::Result<String> {
    read_in(&config_dir()?, name)
}

pub fn save_preference(name: &str, value: &str) -> io::Result<()> {
    save_in(&config_dir()?, name, value)
}

fn file_in(config: &Path, name: &str) -> PathBuf {
    config.join("pr00fview").join(name)
}

fn read_in(config: &Path, name: &str) -> io::Result<String> {
    Ok(fs::read_to_string(file_in(config, name))?
        .trim()
        .to_string())
}

fn save_in(config: &Path, name: &str, value: &str) -> io::Result<()> {
    let file = file_in(config, name);
    // A file the user keeps elsewhere and links here stays linked.
    save(&fs::canonicalize(&file).unwrap_or(file), value)
}

fn save(path: &Path, code: &str) -> io::Result<()> {
    write_atomic(path, format!("{code}\n").as_bytes())
}

/// Replaces `path` with `bytes` through a temporary file in the same directory.
/// Keeps a copy of a file that is about to be replaced without having been understood.
pub(crate) fn set_aside(path: &Path) -> io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".unread");
    write_atomic(&path.with_file_name(name), &fs::read(path)?)
}

/// [`write_atomic`] for what only the user may read, below the user's own folders.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        platform::create_user_dirs(parent)?;
    }
    write_atomic(path, bytes)
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing configuration directory"))?;
    fs::create_dir_all(parent)?;
    let mut file = NamedTempFile::new_in(parent)?;
    file.write_all(bytes)?;
    file.persist(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_preference_is_read_back_from_its_own_file() {
        let config = tempfile::tempdir().unwrap();
        assert!(read_in(config.path(), "zoom").is_err());
        save_in(config.path(), "zoom", "120").unwrap();
        save_in(config.path(), "wrap", "on").unwrap();
        assert_eq!(read_in(config.path(), "zoom").unwrap(), "120");
        assert_eq!(read_in(config.path(), "wrap").unwrap(), "on");
    }
    #[cfg(unix)]
    #[test]
    fn a_linked_file_is_written_through_its_link() {
        let config = tempfile::tempdir().unwrap();
        let kept = config.path().join("kept.md");
        fs::write(&kept, "old\n").unwrap();
        fs::create_dir(config.path().join("pr00fview")).unwrap();
        let link = config.path().join("pr00fview/worker-instructions.md");
        std::os::unix::fs::symlink(&kept, &link).unwrap();
        save_in(config.path(), "worker-instructions.md", "new").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::read_to_string(&kept).unwrap(), "new\n");
    }
    #[test]
    fn changing_language_only_replaces_the_preference() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("pr00fview/language");
        save(&path, "en").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap().trim(), "en");
        save(&path, "es").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap().trim(), "es");
    }
}
