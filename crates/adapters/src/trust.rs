//! Which folders the user said they trust. Kept in the user configuration, never read from the
//! project itself.
use std::{fs, io, path::Path, path::PathBuf};

use crate::{preferences, sha256::sha256_hex};

const TRUSTED: &str = "trusted";
const UNTRUSTED: &str = "untrusted";

fn answer_file(config: &Path, root: &Path) -> PathBuf {
    let root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let key = sha256_hex(root.as_os_str().as_encoded_bytes());
    config.join("pr00fview/trust").join(key)
}

/// The answer given for `root`: `None` when it was never asked. Anything unreadable or unknown
/// is not trust.
pub fn answer_in(config: &Path, root: &Path) -> Option<bool> {
    match fs::read_to_string(answer_file(config, root)) {
        Ok(text) => Some(text.trim() == TRUSTED),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(_) => Some(false),
    }
}

pub fn remember_in(config: &Path, root: &Path, trusted: bool) -> io::Result<()> {
    let answer = if trusted { TRUSTED } else { UNTRUSTED };
    preferences::write_atomic(&answer_file(config, root), format!("{answer}\n").as_bytes())
}

/// [`answer_in`] the user configuration.
pub fn answer(root: &Path) -> Option<bool> {
    preferences::config_dir().map_or(Some(false), |config| answer_in(&config, root))
}

/// [`remember_in`] the user configuration.
pub fn remember(root: &Path, trusted: bool) -> io::Result<()> {
    remember_in(&preferences::config_dir()?, root, trusted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_asked_once_and_only_an_explicit_yes_is_trust() {
        let config = tempfile::tempdir().unwrap();
        let (one, other) = (Path::new("/one"), Path::new("/other"));
        assert_eq!(answer_in(config.path(), one), None);
        remember_in(config.path(), one, false).unwrap();
        assert_eq!(answer_in(config.path(), one), Some(false));
        remember_in(config.path(), one, true).unwrap();
        assert_eq!(answer_in(config.path(), one), Some(true));
        assert_eq!(answer_in(config.path(), other), None);
        fs::write(answer_file(config.path(), other), "yes?").unwrap();
        assert_eq!(answer_in(config.path(), other), Some(false));
    }
}
