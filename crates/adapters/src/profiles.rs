//! The agent profiles the user writes in `profiles.json`, and the one selected.

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

use pr00fview_core::domain::{
    agent::Agent,
    profile::{
        self, Autocompact, Change, Effect, Profile, Refused, SELECTED_PREFERENCE as SELECTED,
        Setup, Tuning,
    },
};
use serde_json::Value;
use tempfile::NamedTempFile;

use crate::{
    platform::{self, Folder},
    preferences::{config_dir, write_atomic, write_private},
};

/// Offered the first time the file is edited. No model is named, as what is offered
/// changes with each agent and account.
const EXAMPLE: &str = r#"{
  "profiles": [
    {
      "name": "Claude",
      "orchestrator": { "agent": "claude" },
      "workers": { "agent": "claude" }
    },
    {
      "name": "Codex",
      "orchestrator": { "agent": "codex" },
      "workers": { "agent": "codex" }
    }
  ]
}
"#;

fn file_in(config: &Path) -> PathBuf {
    config.join("pr00fview/profiles.json")
}

/// The profiles of the user, none without a file. Blocking.
pub fn load() -> io::Result<Vec<Profile>> {
    load_in(&config_dir()?)
}

fn load_in(config: &Path) -> io::Result<Vec<Profile>> {
    match fs::read_to_string(file_in(config)) {
        Ok(text) => parse(&text).map_err(|why| io::Error::new(io::ErrorKind::InvalidData, why)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

/// The selected profile, none when none is chosen. A chosen one that cannot be read or is
/// no longer in the file is an error, never silently another. Blocking.
pub fn active() -> io::Result<Option<Profile>> {
    active_in(&config_dir()?)
}

fn active_in(config: &Path) -> io::Result<Option<Profile>> {
    let stored = match fs::read_to_string(config.join("pr00fview").join(SELECTED)) {
        Ok(stored) if !stored.trim().is_empty() => stored,
        Ok(_) => return Ok(None),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    profile::chosen(&load_in(config)?, &stored)
        .map(|chosen| chosen.cloned())
        .map_err(|_| io::ErrorKind::NotFound.into())
}

/// The name of the default profile, empty for none. Another window may have changed it.
/// Blocking.
pub fn default_name() -> io::Result<String> {
    match fs::read_to_string(config_dir()?.join("pr00fview").join(SELECTED)) {
        Ok(stored) => Ok(stored.trim().to_owned()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e),
    }
}

/// The file to edit, written with examples when there is none. Blocking.
pub fn file() -> io::Result<PathBuf> {
    file_with_examples(&config_dir()?)
}

fn file_with_examples(config: &Path) -> io::Result<PathBuf> {
    let file = file_in(config);
    if !file.try_exists()? {
        write_atomic(&file, EXAMPLE.as_bytes())?;
    }
    Ok(file)
}

/// The profiles and the stored default, empty for none, as an edit left them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stored {
    pub profiles: Vec<Profile>,
    pub default: String,
}

/// Why an edit was not saved.
#[derive(Debug)]
pub enum Failed {
    Refused(Refused),
    /// A file could not be read, understood or written. `InvalidData` for one that does
    /// not parse, which is left as it is.
    Io(io::Error),
}

impl From<io::Error> for Failed {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Makes an edit and saves it, keeping what Pr00fview does not understand. Blocking.
pub fn edit(change: &Change) -> Result<Stored, Failed> {
    let stored = edit_in(&config_dir()?, change)?;
    if let Change::Rename { name, to } = change {
        // Without a state folder no session keeps a profile.
        if let Some(state) = platform::folder(Folder::State) {
            rename_sessions_in(&state, name, to.trim()).map_err(|e| {
                io::Error::new(
                    e.kind(),
                    format!("The profile was renamed, but not in every session: {e}"),
                )
            })?;
        }
    }
    Ok(stored)
}

fn edit_in(config: &Path, change: &Change) -> Result<Stored, Failed> {
    // Edits of this process take turns, so one does not undo another.
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let file = file_in(config);
    let before = read(&file)?;
    let text = before.as_deref().unwrap_or(r#"{"profiles":[]}"#);
    let mut value: Value = serde_json::from_str(text).map_err(invalid)?;
    let profiles = parse(text).map_err(invalid)?;
    let default_file = config.join("pr00fview").join(SELECTED);
    let default = read(&default_file)?.unwrap_or_default();
    let planned = profile::plan(&profiles, &default, change).map_err(Failed::Refused)?;
    let entries = value["profiles"].as_array_mut().expect("parsed as a list");
    let kept = planned.effect == Effect::Keep;
    match planned.effect {
        Effect::Keep => {}
        Effect::Append { profile, like } => {
            let mut entry = like.map_or(Value::Null, |at| entries[at].clone());
            write_entry(&mut entry, like.map(|at| &profiles[at]), &profile);
            entries.push(entry);
        }
        Effect::Replace { at, profile } => {
            write_entry(&mut entries[at], Some(&profiles[at]), &profile);
        }
        Effect::Remove { at } => {
            entries.remove(at);
        }
    }
    let text = if kept {
        text.to_owned()
    } else {
        let text = format!("{value:#}\n");
        replace(&file, &text)?;
        text
    };
    if let Some(name) = &planned.default
        && let Err(error) = replace(&default_file, &format!("{name}\n"))
    {
        // Both or neither: put the profiles back as they were.
        if !kept {
            match &before {
                Some(before) => replace(&file, before)?,
                None => fs::remove_file(&file)?,
            }
        }
        return Err(error.into());
    }
    Ok(Stored {
        profiles: parse(&text).map_err(invalid)?,
        default: planned.default.unwrap_or_else(|| default.trim().to_owned()),
    })
}

fn invalid(why: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

/// The text of a file, `None` without one.
fn read(file: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(file) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Replaces a file atomically. One the user links here stays linked, and keeps who may
/// read it.
fn replace(file: &Path, text: &str) -> io::Result<()> {
    let file = fs::canonicalize(file).unwrap_or_else(|_| file.to_owned());
    let parent = file
        .parent()
        .ok_or_else(|| io::Error::other("Missing configuration directory"))?;
    fs::create_dir_all(parent)?;
    let mut temporary = NamedTempFile::new_in(parent)?;
    temporary.write_all(text.as_bytes())?;
    match fs::metadata(&file) {
        Ok(found) => temporary.as_file().set_permissions(found.permissions())?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    temporary.as_file().sync_all()?;
    temporary.persist(&file)?;
    Ok(())
}

/// The folder, in the user's state folder, of the profile each session keeps.
pub(crate) const SESSION_PROFILES: &str = "pr00fview/session-profiles";

/// Gives every session that kept the profile `from` the name `to`, in every list. One that
/// cannot be moved does not stop the others: the first failure is told once all were tried.
fn rename_sessions_in(state: &Path, from: &str, to: &str) -> io::Result<()> {
    let lists = match fs::read_dir(state.join(SESSION_PROFILES)) {
        Ok(lists) => lists,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let rename = |file: &Path| match fs::read_to_string(file) {
        Ok(kept) if kept.trim() == from => write_private(file, to.as_bytes()),
        // A tab closed meanwhile keeps nothing.
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    };
    let mut failed = None;
    for list in lists {
        let list = list?.path();
        if !list.is_dir() {
            continue;
        }
        match fs::read_dir(&list) {
            Ok(sessions) => {
                for session in sessions {
                    if let Err(e) = session.and_then(|s| rename(&s.path())) {
                        failed.get_or_insert(e);
                    }
                }
            }
            Err(e) => {
                failed.get_or_insert(e);
            }
        }
    }
    failed.map_or(Ok(()), Err)
}

/// Writes into `entry` what differs between `before` and `after`, leaving the rest.
fn write_entry(entry: &mut Value, before: Option<&Profile>, after: &Profile) {
    if before.is_none_or(|before| before.name != after.name) {
        entry["name"] = after.name.as_str().into();
    }
    let roles = [
        (
            "orchestrator",
            before.map(|p| &p.orchestrator),
            &after.orchestrator,
        ),
        ("workers", before.map(|p| &p.workers), &after.workers),
    ];
    for (key, before, after) in roles {
        if before == Some(after) {
            continue;
        }
        let role = &mut entry[key];
        if before.is_none_or(|before| before.agent != after.agent) {
            role["agent"] = after.agent.command().into();
        }
        if before.is_none_or(|s| s.autocompact != after.autocompact) {
            match after.autocompact {
                Autocompact::Global => {
                    if let Some(object) = role.as_object_mut() {
                        object.shift_remove("autocompact");
                    }
                }
                Autocompact::Max => role["autocompact"] = "max".into(),
                Autocompact::Native => role["autocompact"] = "native".into(),
                Autocompact::Percent(p) => role["autocompact"] = p.to_string().into(),
                Autocompact::Tokens(n) => role["autocompact"] = n.get().into(),
            }
        }
        let asked = [
            (
                "model",
                before.map(|s| &s.tuning.model),
                &after.tuning.model,
            ),
            (
                "effort",
                before.map(|s| &s.tuning.effort),
                &after.tuning.effort,
            ),
        ];
        for (key, before, after) in asked {
            if before == Some(after) {
                continue;
            }
            match (after, role.as_object_mut()) {
                (Some(text), _) => role[key] = text.as_str().into(),
                (None, Some(role)) => {
                    role.shift_remove(key);
                }
                (None, None) => {}
            }
        }
    }
}

fn parse(text: &str) -> Result<Vec<Profile>, String> {
    let value: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let list = value["profiles"]
        .as_array()
        .ok_or("\"profiles\" must be a list")?;
    let mut profiles: Vec<Profile> = Vec::new();
    for entry in list {
        let name = entry["name"].as_str().map(str::trim).unwrap_or_default();
        if name.is_empty() {
            return Err("every profile needs a \"name\"".into());
        }
        if profiles.iter().any(|p| p.name == name) {
            return Err(format!("two profiles are named {name}"));
        }
        let role = |key: &str| role(&entry[key]).map_err(|why| format!("{name}, {key}: {why}"));
        profiles.push(Profile {
            name: name.into(),
            orchestrator: role("orchestrator")?,
            workers: role("workers")?,
        });
    }
    Ok(profiles)
}

fn role(value: &Value) -> Result<Setup, String> {
    let command = value["agent"].as_str().ok_or("needs an \"agent\"")?;
    let agent = Agent::from_command(command).ok_or_else(|| format!("unknown agent {command}"))?;
    let text = |key: &str| match &value[key] {
        Value::Null => Ok(None),
        Value::String(text) => Ok(Some(text.clone()).filter(|t| !t.is_empty())),
        _ => Err(format!("\"{key}\" must be text")),
    };
    let autocompact = match &value["autocompact"] {
        Value::Null => Some(Autocompact::Global),
        Value::String(s) => Autocompact::preset(s),
        n => n
            .as_u64()
            .and_then(std::num::NonZeroU64::new)
            .map(Autocompact::Tokens),
    }
    .ok_or("autocompact must be native, max or a positive token count")?;
    Ok(Setup {
        agent,
        autocompact,
        tuning: Tuning {
            model: text("model")?,
            effort: text("effort")?,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autocompact_round_trips_per_role_and_rejects_invalid_limits() {
        let mut entry = serde_json::json!({
            "name":"Mixed",
            "orchestrator":{"agent":"claude","autocompact":"native"},
            "workers":{"agent":"codex","autocompact":123456}
        });
        let read = |entry: &Value| parse(&serde_json::json!({"profiles":[entry]}).to_string());
        let profile = read(&entry).unwrap().remove(0);
        let mut written = Value::Null;
        write_entry(&mut written, None, &profile);
        assert_eq!(written, entry);
        entry["workers"]["autocompact"] = "max".into();
        let changed = read(&entry).unwrap().remove(0);
        write_entry(&mut written, Some(&profile), &changed);
        assert_eq!(written, entry);
        for bad in [0.into(), (-1).into(), "101%".into(), "bad".into()] {
            entry["workers"]["autocompact"] = bad;
            assert!(read(&entry).is_err());
        }
    }

    #[test]
    fn a_rename_moves_the_sessions_of_every_list_that_had_the_old_name() {
        let state = tempfile::tempdir().unwrap();
        let root = state.path().join(SESSION_PROFILES);
        for (list, tab, name) in [
            ("a", "1", "Cheap"),
            ("a", "2", "Other"),
            ("b", "7", "Cheap"),
        ] {
            fs::create_dir_all(root.join(list)).unwrap();
            fs::write(root.join(list).join(tab), name).unwrap();
        }
        rename_sessions_in(state.path(), "Cheap", "Thrifty").unwrap();
        let kept = |list: &str, tab: &str| fs::read_to_string(root.join(list).join(tab)).unwrap();
        assert_eq!(kept("a", "1"), "Thrifty");
        assert_eq!(kept("a", "2"), "Other");
        assert_eq!(kept("b", "7"), "Thrifty");
    }

    #[test]
    fn a_session_that_cannot_be_moved_does_not_leave_the_others_behind() {
        let state = tempfile::tempdir().unwrap();
        let root = state.path().join(SESSION_PROFILES);
        for list in ["a", "b", "c"] {
            fs::create_dir_all(root.join(list)).unwrap();
            fs::write(root.join(list).join("1"), "Cheap").unwrap();
        }
        // Neither a folder where a session's file goes nor a stray file is a session.
        fs::create_dir(root.join("b").join("2")).unwrap();
        fs::write(root.join("stray"), "Cheap").unwrap();
        assert!(rename_sessions_in(state.path(), "Cheap", "Thrifty").is_err());
        for list in ["a", "b", "c"] {
            let kept = fs::read_to_string(root.join(list).join("1")).unwrap();
            assert_eq!(kept, "Thrifty", "{list}");
        }
    }

    #[test]
    fn a_rename_without_sessions_has_nothing_to_move() {
        let state = tempfile::tempdir().unwrap();
        rename_sessions_in(state.path(), "Cheap", "Thrifty").unwrap();
    }

    #[test]
    fn a_profile_names_an_agent_and_optionally_its_model_and_effort() {
        let profiles = parse(
            r#"{"profiles":[{"name":"Cheap",
                "orchestrator":{"agent":"claude","model":"opus","effort":"high"},
                "workers":{"agent":"codex"}}]}"#,
        )
        .unwrap();
        assert_eq!(
            profiles[0].orchestrator.tuning.model.as_deref(),
            Some("opus")
        );
        assert_eq!(
            profiles[0].orchestrator.tuning.effort.as_deref(),
            Some("high")
        );
        assert_eq!(profiles[0].workers, Setup::plain(Agent::Codex));
    }

    #[test]
    fn a_profile_file_that_is_wrong_says_why() {
        for (text, why) in [
            ("{", "EOF"),
            ("{}", "profiles"),
            (r#"{"profiles":[{}]}"#, "name"),
            (
                r#"{"profiles":[{"name":"a","orchestrator":{"agent":"nope"}}]}"#,
                "unknown agent nope",
            ),
        ] {
            let error = parse(text).unwrap_err();
            assert!(error.contains(why), "{text}: {error}");
        }
    }

    #[test]
    fn the_profile_file_starts_with_examples_and_is_never_replaced() {
        let config = tempfile::tempdir().unwrap();
        let config = config.path();
        assert!(load_in(config).unwrap().is_empty());
        let file = file_with_examples(config).unwrap();
        let names: Vec<_> = load_in(config)
            .unwrap()
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(names, ["Claude", "Codex"]);
        assert!(active_in(config).unwrap().is_none());
        fs::write(config.join("pr00fview").join(SELECTED), "Codex\n").unwrap();
        assert_eq!(
            active_in(config).unwrap().unwrap().workers.agent,
            Agent::Codex
        );
        for broken in ["{", "{\"profiles\":[]}"] {
            fs::write(&file, broken).unwrap();
            assert!(active_in(config).is_err(), "{broken}");
        }
        fs::write(&file, "{\"profiles\":[]}").unwrap();
        file_with_examples(config).unwrap();
        assert!(load_in(config).unwrap().is_empty());
    }

    /// A configuration folder holding `text` as profiles.json and `default` as the default.
    fn stored(text: &str, default: &str) -> tempfile::TempDir {
        let config = tempfile::tempdir().unwrap();
        write_atomic(&file_in(config.path()), text.as_bytes()).unwrap();
        fs::write(default_in(config.path()), default).unwrap();
        config
    }

    fn default_in(config: &Path) -> PathBuf {
        config.join("pr00fview").join(SELECTED)
    }

    fn json(config: &Path) -> Value {
        serde_json::from_str(&fs::read_to_string(file_in(config)).unwrap()).unwrap()
    }

    const EXTRA: &str = r#"{"version":7,"profiles":[
        {"name":"A","color":"red",
         "orchestrator":{"agent":"claude","model":"opus","sandbox":[1]},
         "workers":{"agent":"codex","effort":null}},
        {"name":"B","orchestrator":{"agent":"pi"},"workers":{"agent":"pi"}}
    ],"note":{"z":1,"a":2}}"#;

    fn rename(name: &str, to: &str) -> Change {
        Change::Rename {
            name: name.into(),
            to: to.into(),
        }
    }

    #[test]
    fn chat_compaction_saves_only_the_selected_role_and_survives_reopening() {
        let dir = stored(EXTRA, "B\n");
        let config = dir.path();
        let mut expected = json(config);
        let mut change = Change::Compact {
            name: "A".into(),
            worker: false,
            agent: Agent::ClaudeCode,
            model: Some("opus".into()),
            limit: Autocompact::Tokens(76543.try_into().unwrap()),
        };
        let saved = edit_in(config, &change).unwrap();
        assert_eq!(saved.default, "B");
        assert_eq!(load_in(config).unwrap(), saved.profiles);
        expected["profiles"][0]["orchestrator"]["autocompact"] = 76543.into();
        assert_eq!(json(config), expected);
        if let Change::Compact { limit, .. } = &mut change {
            *limit = Autocompact::Global;
        }
        edit_in(config, &change).unwrap();
        assert_eq!(json(config), serde_json::from_str::<Value>(EXTRA).unwrap());
    }

    #[test]
    fn an_edit_keeps_what_is_not_understood() {
        let config = stored(EXTRA, "A\n");
        let config = config.path();
        let saved = edit_in(config, &rename("A", "C")).unwrap();
        assert_eq!(saved.default, "C");
        assert_eq!(saved.profiles, load_in(config).unwrap());
        assert_eq!(active_in(config).unwrap().unwrap().name, "C");
        let mut expected: Value = serde_json::from_str(EXTRA).unwrap();
        expected["profiles"][0]["name"] = "C".into();
        assert_eq!(json(config), expected);
        let text = fs::read_to_string(file_in(config)).unwrap();
        let at = |key: &str| text.find(key).unwrap();
        assert!(at("\"version\"") < at("\"profiles\""));
        assert!(at("\"z\"") < at("\"a\""));

        let mut changed = saved.profiles[0].clone();
        changed.orchestrator = Setup::plain(Agent::Codex);
        changed.workers.tuning.model = Some("small".into());
        edit_in(config, &Change::Set(changed)).unwrap();
        expected["profiles"][0]["orchestrator"] =
            serde_json::json!({"agent":"codex","sandbox":[1]});
        expected["profiles"][0]["workers"]["model"] = "small".into();
        assert_eq!(json(config), expected);

        let copy = Change::Duplicate {
            name: "C".into(),
            to: "D".into(),
        };
        edit_in(config, &copy).unwrap();
        let mut copied = expected["profiles"][0].clone();
        copied["name"] = "D".into();
        assert_eq!(json(config)["profiles"][2], copied);

        let saved = edit_in(config, &Change::Delete { name: "C".into() }).unwrap();
        assert_eq!(saved.default, "");
        assert!(active_in(config).unwrap().is_none());
        assert_eq!(json(config)["profiles"].as_array().unwrap().len(), 2);
        assert_eq!(json(config)["note"], expected["note"]);
    }

    #[test]
    fn a_first_profile_creates_the_file_and_becomes_the_default_only_when_asked() {
        let config = tempfile::tempdir().unwrap();
        let config = config.path();
        let new = Profile {
            name: "New".into(),
            orchestrator: Setup::plain(Agent::Pi),
            workers: Setup::plain(Agent::Codex),
        };
        let saved = edit_in(config, &Change::Create(new.clone())).unwrap();
        assert_eq!(saved.profiles, std::slice::from_ref(&new));
        assert_eq!(load_in(config).unwrap(), [new]);
        assert!(!default_in(config).exists());
        edit_in(config, &Change::SetDefault(Some("New".into()))).unwrap();
        assert_eq!(active_in(config).unwrap().unwrap().name, "New");
    }

    #[test]
    fn a_file_that_does_not_parse_and_a_refused_edit_change_nothing() {
        for text in ["{", "{}", r#"{"profiles":[{"name":"A"}]}"#] {
            let config = stored(text, "A");
            let config = config.path();
            let failed = edit_in(config, &Change::Delete { name: "A".into() });
            assert!(
                matches!(&failed, Err(Failed::Io(e)) if e.kind() == io::ErrorKind::InvalidData),
                "{failed:?}"
            );
            assert_eq!(fs::read_to_string(file_in(config)).unwrap(), text);
            assert_eq!(fs::read_to_string(default_in(config)).unwrap(), "A");
        }
        let config = stored(EXTRA, "A");
        let failed = edit_in(config.path(), &rename("A", "B"));
        assert!(matches!(failed, Err(Failed::Refused(Refused::NameTaken))));
        let file = file_in(config.path());
        assert_eq!(fs::read_to_string(file).unwrap(), EXTRA);
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_file_stays_linked_with_its_permissions() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let config = stored(EXTRA, "");
        let file = file_in(config.path());
        let kept = config.path().join("kept.json");
        fs::rename(&file, &kept).unwrap();
        fs::set_permissions(&kept, fs::Permissions::from_mode(0o640)).unwrap();
        symlink(&kept, &file).unwrap();
        edit_in(config.path(), &rename("A", "C")).unwrap();
        assert!(fs::symlink_metadata(&file).unwrap().is_symlink());
        assert!(fs::read_to_string(&kept).unwrap().contains("\"C\""));
        let mode = fs::metadata(&kept).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o640);
    }

    #[cfg(unix)]
    #[test]
    fn the_profiles_are_put_back_when_the_default_cannot_be_saved() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let config = stored(EXTRA, "");
        let config = config.path();
        let locked = config.join("locked");
        fs::create_dir(&locked).unwrap();
        fs::write(locked.join("default"), "A").unwrap();
        fs::remove_file(default_in(config)).unwrap();
        symlink(locked.join("default"), default_in(config)).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
        let failed = edit_in(config, &rename("A", "C"));
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(matches!(failed, Err(Failed::Io(_))), "{failed:?}");
        assert_eq!(fs::read_to_string(file_in(config)).unwrap(), EXTRA);
        assert_eq!(fs::read_to_string(default_in(config)).unwrap(), "A");
    }
}
