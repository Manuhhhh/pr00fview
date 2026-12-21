//! Per-user settings live outside the workspace, alongside the extensions directory.
use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

/// The absolute per-user configuration directory (`$XDG_CONFIG_HOME` or `$HOME/.config`).
pub(crate) fn config_dir() -> io::Result<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(".config"))
        })
        .ok_or_else(|| io::Error::other("No user configuration directory"))
}

fn path() -> io::Result<PathBuf> {
    Ok(config_dir()?.join("proofview/language"))
}

pub fn language() -> io::Result<String> {
    fs::read_to_string(path()?)
}

pub fn save_language(code: &str) -> io::Result<()> {
    save(&path()?, code)
}

fn save(path: &Path, code: &str) -> io::Result<()> {
    write_atomic(path, format!("{code}\n").as_bytes())
}

/// Replaces `path` with `bytes` through a temporary file in the same directory.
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
    fn changing_language_only_replaces_the_preference() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("proofview/language");
        save(&path, "en").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap().trim(), "en");
        save(&path, "es").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap().trim(), "es");
    }
}
