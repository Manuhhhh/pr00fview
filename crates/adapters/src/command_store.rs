//! The declared commands and what each run printed, private files of the user's state folder.
//! Nothing is read from a repository.
use crate::{
    per_folder::PerFolder,
    platform::{self, Folder},
    preferences,
    terminal::{declaration_value, read_declaration},
};
use pr00fview_core::domain::commands::{Declaration, Limit};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{self, Write},
    path::{Path, PathBuf},
};

/// The preference holding the [`Limit`].
const LIMIT: &str = "command-limit";

/// The most a log holds before it is emptied: a command that prints without end must not
/// fill the disk.
const MAX_LOG: u64 = 16 << 20;

/// One list for the user: each declaration names its folder.
fn store() -> (PerFolder, &'static Path) {
    (PerFolder::for_user("commands"), Path::new("all"))
}

pub(crate) fn load() -> io::Result<Vec<Declaration>> {
    let (store, key) = store();
    store.load(key, "commands", decode)
}

pub(crate) fn save(declarations: &[Declaration]) -> io::Result<()> {
    let (store, key) = store();
    let declarations: Vec<Value> = declarations.iter().map(declaration_value).collect();
    let text = json!({"version": 1, "commands": declarations}).to_string();
    store.save(key, Some(text.as_bytes()))
}

fn decode(bytes: &[u8]) -> Option<Vec<Declaration>> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    if value["version"] != 1 {
        return None;
    }
    let commands = value["commands"].as_array()?.iter();
    commands.map(read_declaration).collect()
}

/// Whether any command was declared: a window then asks the service for them, as their buttons
/// would otherwise be missing until a terminal is opened.
pub fn any() -> bool {
    load().is_ok_and(|all| !all.is_empty())
}

pub(crate) fn limit() -> Limit {
    Limit::from_stored(&preferences::preference(LIMIT).unwrap_or_default())
}

pub(crate) fn save_limit(limit: Limit) -> io::Result<()> {
    preferences::save_preference(LIMIT, &limit.stored())
}

/// Where the output of the command `id` goes.
pub(crate) fn log_file(id: u64) -> io::Result<PathBuf> {
    let state = platform::folder(Folder::State).ok_or(io::ErrorKind::NotFound)?;
    Ok(state
        .join("pr00fview/command-logs")
        .join(format!("{id}.log")))
}

/// An empty private log, open to be written.
pub(crate) fn new_log(path: &Path) -> io::Result<File> {
    preferences::write_private(path, b"")?;
    File::options().append(true).open(path)
}

/// Empties a log that grew past [`MAX_LOG`], saying so in it. What writes to it appends, so
/// it goes on after that line.
pub(crate) fn trim_log(path: &Path) -> io::Result<()> {
    if std::fs::metadata(path)?.len() <= MAX_LOG {
        return Ok(());
    }
    File::options().write(true).open(path)?.set_len(0)?;
    let note = format!(
        "pr00fview: the log passed {} MiB and was emptied\n",
        MAX_LOG >> 20
    );
    File::options()
        .append(true)
        .open(path)?
        .write_all(note.as_bytes())
}
