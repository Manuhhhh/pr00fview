//! Per-user settings live outside the workspace, alongside the extensions directory.
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

use crate::platform::{self, Folder};
use pr00fview_core::domain::agent::{AI_PREFERENCE, AiFeature, WELCOME_PREFERENCE};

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

/// Whether to ask this user how they want Pr00fview: nothing of theirs is stored yet, or
/// they were asked and have not answered. Call it before anything is written.
pub fn first_run() -> bool {
    match (config_dir(), platform::folder(Folder::State)) {
        (Ok(config), Some(state)) => first_run_in(&config, &state),
        // What cannot be looked at is taken as someone's.
        _ => false,
    }
}

fn first_run_in(config: &Path, state: &Path) -> bool {
    match read_in(config, WELCOME_PREFERENCE) {
        Ok(stored) => return stored == "pending",
        Err(e) if e.kind() != io::ErrorKind::NotFound => return false,
        Err(_) => {}
    }
    // Extensions can be installed from the command line before the window is ever opened.
    let empty = |folder: PathBuf| match fs::read_dir(folder) {
        Ok(mut entries) => entries.all(|e| e.is_ok_and(|e| e.file_name() == "extensions")),
        Err(e) => e.kind() == io::ErrorKind::NotFound,
    };
    empty(config.join("pr00fview")) && empty(state.join("pr00fview"))
}

/// A stored preference, as written by [`save_preference`].
pub fn preference(name: &str) -> io::Result<String> {
    read_in(&config_dir()?, name)
}

pub fn save_preference(name: &str, value: &str) -> io::Result<()> {
    save_in(&config_dir()?, name, value)
}

/// The stored AI choices, after making `changes` in one write; none only reads them. The file
/// is read each time: another window may have written it, and writing from an older copy
/// would undo what it turned off. Blocking.
pub fn ai_choices(changes: &[(AiFeature, bool)]) -> io::Result<String> {
    ai_choices_in(&config_dir()?, changes)
}

fn ai_choices_in(config: &Path, changes: &[(AiFeature, bool)]) -> io::Result<String> {
    let stored = match read_in(config, AI_PREFERENCE) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        read => read?,
    };
    if changes.is_empty() {
        return Ok(stored);
    }
    let changed = AiFeature::stored(|f| {
        let change = changes.iter().rev().find(|(feature, _)| *feature == f);
        change.map_or_else(|| f.chosen(&stored), |&(_, on)| on)
    });
    save_in(config, AI_PREFERENCE, &changed)?;
    Ok(changed)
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
    fn changing_an_ai_choice_keeps_what_another_window_turned_off() {
        let config = tempfile::tempdir().unwrap();
        let config = config.path();
        assert_eq!(ai_choices_in(config, &[]).unwrap(), "");
        save_in(config, AI_PREFERENCE, "spawn=off").unwrap();
        let change = [(AiFeature::Notify, false)];
        assert_eq!(
            ai_choices_in(config, &change).unwrap(),
            "spawn=off\nnotify=off"
        );
        let change = [(AiFeature::Spawn, true)];
        assert_eq!(ai_choices_in(config, &change).unwrap(), "notify=off");
        assert_eq!(read_in(config, AI_PREFERENCE).unwrap(), "notify=off");
    }

    #[test]
    fn only_a_user_with_nothing_stored_is_asked_until_they_answer() {
        let (config, state) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (config, state) = (config.path(), state.path());
        assert!(first_run_in(config, state));
        fs::create_dir_all(config.join("pr00fview/extensions")).unwrap();
        assert!(first_run_in(config, state));
        // Asked, then closed without answering: asked again, whatever was stored meanwhile.
        save_in(config, WELCOME_PREFERENCE, "pending").unwrap();
        save_in(config, "zoom", "120").unwrap();
        assert!(first_run_in(config, state));
        save_in(config, WELCOME_PREFERENCE, "done").unwrap();
        assert!(!first_run_in(config, state));
    }

    #[test]
    fn someone_with_settings_or_state_is_never_asked() {
        let (config, state) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        fs::create_dir_all(state.path().join("pr00fview/drafts")).unwrap();
        assert!(!first_run_in(config.path(), state.path()));
        let empty = tempfile::tempdir().unwrap();
        save_in(config.path(), "palette", "Nord").unwrap();
        assert!(!first_run_in(config.path(), empty.path()));
    }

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
