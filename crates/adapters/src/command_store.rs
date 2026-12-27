//! The declared commands and what each run printed, private files of the user's state folder.
//! Nothing is read from a repository.
use crate::{
    per_folder::PerFolder,
    platform::{self, Folder},
    preferences,
    terminal::{declaration_value, line_value, read_declaration, read_kind, read_line},
};
use pr00fview_core::domain::commands::{Declaration, Grant, Limit, Place};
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

/// The declarations and the grants; `None` for a list stored before there were grants.
pub(crate) type Stored = (Vec<Declaration>, Option<Vec<Grant>>);

pub(crate) fn load() -> io::Result<Stored> {
    let (store, key) = store();
    let read = store.load(key, "commands", |bytes| decode(bytes).map(|all| vec![all]))?;
    Ok(read.into_iter().next().unwrap_or_default())
}

pub(crate) fn save(declarations: &[Declaration], grants: &[Grant]) -> io::Result<()> {
    let (store, key) = store();
    let declarations: Vec<Value> = declarations.iter().map(declaration_value).collect();
    let grants: Vec<Value> = grants.iter().map(grant_value).collect();
    let text = json!({"version": 1, "commands": declarations, "grants": grants}).to_string();
    store.save(key, Some(text.as_bytes()))
}

fn grant_value(grant: &Grant) -> Value {
    json!({
        "repository": grant.place.repository.to_string_lossy(),
        "within": grant.place.within.to_string_lossy(),
        "label": grant.label, "command": line_value(&grant.command, grant.allow_args), "overrides": grant.overrides,
        "kind": grant.kind.name(),
    })
}

fn read_grant(value: &Value) -> Option<Grant> {
    let (command, allow_args) = read_line(&value["command"])?;
    Some(Grant {
        place: Place {
            repository: value["repository"].as_str()?.into(),
            within: value["within"].as_str()?.into(),
        },
        label: value["label"].as_str()?.into(),
        command,
        allow_args,
        overrides: value["overrides"].as_bool()?,
        kind: read_kind(&value["kind"], value["label"].as_str()?),
    })
}

fn decode(bytes: &[u8]) -> Option<Stored> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    if value["version"] != 1 {
        return None;
    }
    let commands = value["commands"].as_array()?.iter();
    let declarations = commands.map(read_declaration).collect::<Option<_>>()?;
    let grants = match value["grants"].as_array() {
        Some(all) => Some(all.iter().map(read_grant).collect::<Option<_>>()?),
        None => None,
    };
    Some((declarations, grants))
}

/// Whether any command was declared: a window then asks the service for them, as their buttons
/// would otherwise be missing until a terminal is opened.
pub fn any() -> bool {
    load().is_ok_and(|(all, _)| !all.is_empty())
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

#[cfg(test)]
mod tests {
    use super::*;
    use pr00fview_core::domain::commands::Kind;

    #[test]
    fn reusable_commands_store_the_last_arguments_but_grant_only_the_base() {
        let stored = br#"{"version":1,"commands":[
            {"id":1,"folder":"/w","label":"test","command":{"base":"make test"},
             "overrides":false,"approved":true,"args":["a b",""],"last":["passed",5]}],
            "grants":[{"repository":"/w","within":"","label":"test","command":{"base":"make test"},
             "overrides":false}]}"#;
        let (declarations, grants) = decode(stored).unwrap();
        let d = &declarations[0];
        assert!(d.allow_args && d.approved && d.last.is_some());
        assert_eq!(d.args, ["a b", ""]);
        let value = declaration_value(d);
        assert!(!value["command"].is_string());
        assert_eq!(read_declaration(&value).as_ref(), Some(d));
        let grant = &grants.unwrap()[0];
        assert!(grant.allow_args);
        let value = grant_value(grant);
        assert!(!value["command"].is_string() && value.get("args").is_none());
        assert_eq!(read_grant(&value).as_ref(), Some(grant));
    }

    #[test]
    fn what_was_stored_without_a_category_takes_that_of_its_label() {
        let stored = br#"{"version": 1, "commands": [
            {"id": 1, "folder": "/w", "label": "test", "command": "t", "overrides": false,
             "approved": true, "longest": null, "last": null},
            {"id": 2, "folder": "/w", "label": "dev", "command": "d", "overrides": false,
             "approved": true, "kind": "run", "longest": null, "last": null}],
            "grants": [{"repository": "/w", "within": "", "label": "lint", "command": "l",
             "overrides": false}]}"#;
        let (declarations, grants) = decode(stored).unwrap();
        let kinds: Vec<_> = declarations.iter().map(|d| d.kind).collect();
        assert_eq!(kinds, [Kind::Test, Kind::Run]);
        assert!(declarations.iter().all(|d| d.approved));
        assert_eq!(grants.unwrap()[0].kind, Kind::Lint);
    }
}
