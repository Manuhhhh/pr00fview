//! The list on disk, outside any repository: names, folders, tabs, ids and last states.
//! One window at a time owns it.

use crate::preferences::write_atomic;
use pr00fview_core::{
    domain::agent::Agent,
    domain::terminal::{Session, Sessions, Tab, TabState},
    ports::terminal::SavedList,
};
use serde_json::{Value, json};
use std::{
    fs::{self, File, TryLockError},
    io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const VERSION: u64 = 1;
const NEVER_ASK: &str = "never-ask";

pub enum OpenError {
    /// Another window holds the list.
    Locked,
    /// The list cannot be read; it is left untouched.
    Failed(String),
}

pub struct Store {
    path: PathBuf,
    /// Labels the terminals of this list, so no other terminal is ever touched.
    pub list_id: String,
    _lock: Lock,
}

/// The held lock file. Closing it is not enough to free the list: a `fork` on another thread
/// copies the descriptor until its `exec`, so the lock is released by name.
struct Lock(File);

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

fn lock(path: &Path) -> Result<Lock, OpenError> {
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .map_err(failed)?;
    match file.try_lock() {
        Ok(()) => Ok(Lock(file)),
        Err(TryLockError::WouldBlock) => Err(OpenError::Locked),
        Err(TryLockError::Error(e)) => Err(failed(e)),
    }
}

fn failed(error: io::Error) -> OpenError {
    OpenError::Failed(error.to_string())
}

impl Store {
    /// Takes the list under `folder`, creating it when it does not exist.
    pub fn open(folder: &Path) -> Result<(Self, SavedList), OpenError> {
        fs::create_dir_all(folder).map_err(failed)?;
        let lock = lock(&folder.join("terminals.lock"))?;
        let path = folder.join("terminals.json");
        let mut store = Self {
            path,
            list_id: new_list_id(),
            _lock: lock,
        };
        let mut list = match fs::read(&store.path) {
            Ok(bytes) => {
                let (list_id, list) = decode(&bytes).ok_or_else(|| {
                    OpenError::Failed(format!("Unreadable list: {}", store.path.display()))
                })?;
                store.list_id = list_id;
                list
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let list = SavedList::default();
                store.save(&list).map_err(failed)?;
                list
            }
            Err(e) => return Err(failed(e)),
        };
        // A preference beside the language, not part of the list.
        list.close_without_asking = fs::read_to_string(store.close_preference())
            .is_ok_and(|choice| choice.trim() == NEVER_ASK);
        Ok((store, list))
    }

    fn close_preference(&self) -> PathBuf {
        self.path.with_file_name("close-terminals")
    }

    pub fn save(&self, list: &SavedList) -> io::Result<()> {
        if list.close_without_asking {
            write_atomic(
                &self.close_preference(),
                format!("{NEVER_ASK}\n").as_bytes(),
            )?;
        }
        write_atomic(&self.path, &encode(&self.list_id, list))
    }
}

fn new_list_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!(
        "{:08x}",
        (nanos as u32) ^ std::process::id().rotate_left(16)
    )
}

fn state_name(state: TabState) -> &'static str {
    match state {
        TabState::Starting => "starting",
        TabState::Live => "live",
        TabState::Ended(_) => "ended",
        TabState::Interrupted => "interrupted",
    }
}

fn encode(list_id: &str, list: &SavedList) -> Vec<u8> {
    let sessions: Vec<Value> = list
        .sessions
        .all()
        .iter()
        .map(|session| {
            let tabs: Vec<Value> = session
                .tabs
                .iter()
                .map(|tab| {
                    let exit = match tab.state {
                        TabState::Ended(exit) => exit,
                        _ => None,
                    };
                    let mut value = json!({
                        "id": tab.id,
                        "number": tab.number,
                        "state": state_name(tab.state),
                        "exit": exit,
                    });
                    if let Some(name) = session.tab_name(tab.id) {
                        value["name"] = name.into();
                    }
                    // Only integrated agents have it; a window from before ignores it.
                    if let Some(agent) = list.sessions.integrated_agent(tab.id) {
                        value["integrated"] = match agent {
                            Agent::OpenCode => true.into(),
                            _ => agent.command().into(),
                        };
                    }
                    // Added later too: the chat goes on with it after a restart.
                    if let Some(conversation) = list.sessions.conversation(tab.id) {
                        value["conversation"] = conversation.into();
                    }
                    value
                })
                .collect();
            let mut value = json!({
                "id": session.id,
                "name": session.name,
                "cwd": session.cwd.to_string_lossy(),
                "active": session.active_tab().id,
                "last_number": session.last_number(),
                "tabs": tabs,
            });
            // Only workers have it; a window from before ignores it.
            if let Some(tab) = session.spawned_by() {
                value["spawned_by"] = tab.into();
            }
            value
        })
        .collect();
    json!({
        "version": VERSION,
        "list": list_id,
        "last_id": list.sessions.last_id(),
        "last_tab": list.sessions.last_tab(),
        "visible": list.visible,
        "sessions": sessions,
    })
    .to_string()
    .into_bytes()
}

fn decode_tab(value: &Value) -> Option<Tab> {
    let state = match value["state"].as_str()? {
        "starting" => TabState::Starting,
        "live" => TabState::Live,
        "ended" => TabState::Ended(value["exit"].as_i64().and_then(|e| i32::try_from(e).ok())),
        "interrupted" => TabState::Interrupted,
        _ => return None,
    };
    Some(Tab {
        id: value["id"].as_u64()?,
        number: u32::try_from(value["number"].as_u64()?).ok()?,
        state,
    })
}

fn decode_session(value: &Value) -> Option<Session> {
    let tabs = value["tabs"]
        .as_array()?
        .iter()
        .map(decode_tab)
        .collect::<Option<Vec<_>>>()?;
    Session::restore(
        value["id"].as_u64()?,
        value["name"].as_str()?.to_string(),
        value["cwd"].as_str()?.into(),
        tabs,
        value["active"].as_u64()?,
        u32::try_from(value["last_number"].as_u64()?).ok()?,
    )
}

fn decode(bytes: &[u8]) -> Option<(String, SavedList)> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    if value["version"].as_u64()? != VERSION {
        return None;
    }
    let sessions = value["sessions"]
        .as_array()?
        .iter()
        .map(decode_session)
        .collect::<Option<Vec<_>>>()?;
    let mut sessions = Sessions::restore(
        sessions,
        value["last_id"].as_u64()?,
        value["last_tab"].as_u64()?,
    );
    for tab in value["sessions"]
        .as_array()?
        .iter()
        .flat_map(|s| s["tabs"].as_array().into_iter().flatten())
    {
        if let (Some(id), Some(name)) = (tab["id"].as_u64(), tab["name"].as_str()) {
            sessions.rename_tab(id, name);
        }
        match &tab["integrated"] {
            Value::Bool(true) => sessions.set_integrated(tab["id"].as_u64()?),
            Value::String(name) => {
                sessions.set_integrated_agent(tab["id"].as_u64()?, Agent::from_command(name)?)
            }
            Value::Null | Value::Bool(false) => {}
            _ => return None,
        }
        if let (Some(id), Some(conversation)) = (tab["id"].as_u64(), tab["conversation"].as_str()) {
            sessions.set_conversation(id, Some(conversation.into()));
        }
    }
    for session in value["sessions"].as_array()? {
        if let (Some(id), Some(tab)) = (session["id"].as_u64(), session["spawned_by"].as_u64()) {
            sessions.set_spawner(id, tab);
        }
    }
    let list = SavedList {
        sessions,
        visible: value["visible"].as_u64(),
        close_without_asking: false,
    };
    Some((value["list"].as_str()?.to_string(), list))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opened(folder: &Path) -> (Store, SavedList) {
        Store::open(folder).ok().expect("open the list")
    }

    #[test]
    fn the_list_round_trips_with_its_ids_and_states_and_holds_nothing_else() {
        let home = tempfile::tempdir().unwrap();
        let (store, mut list) = opened(home.path());
        let id = list.sessions.create(Path::new("/w/api"));
        let first = list.sessions.get(id).unwrap().active_tab().id;
        let second = list.sessions.open_tab(id).unwrap();
        list.sessions.set_state(first, TabState::Ended(Some(2)));
        list.sessions.set_state(second, TabState::Live);
        list.sessions.rename(id, "Review API");
        list.sessions.rename_tab(second, "build");
        list.sessions.set_integrated(second);
        for agent in Agent::ALL {
            let tab = list.sessions.open_tab(id).unwrap();
            list.sessions.set_integrated_agent(tab, agent);
            list.sessions
                .set_conversation(tab, Some(format!("session-{tab}")));
        }
        list.visible = Some(id);
        store.save(&list).unwrap();
        let list_id = store.list_id.clone();
        drop(store);

        let (store, read) = opened(home.path());

        assert_eq!(read, list);
        assert_eq!(store.list_id, list_id);
        let text = fs::read_to_string(home.path().join("terminals.json")).unwrap();
        let value: Value = serde_json::from_str(&text).unwrap();
        let mut keys: Vec<&String> = value["sessions"][0].as_object().unwrap().keys().collect();
        keys.sort();
        assert_eq!(keys, ["active", "cwd", "id", "last_number", "name", "tabs"]);
    }

    #[test]
    fn the_conversation_of_a_chat_survives_a_restart() {
        let home = tempfile::tempdir().unwrap();
        let (store, mut list) = opened(home.path());
        let id = list.sessions.create(Path::new("/w/api"));
        let tab = list.sessions.get(id).unwrap().active_tab().id;
        list.sessions.set_integrated_agent(tab, Agent::ClaudeCode);
        list.sessions.set_conversation(tab, Some("abc-1".into()));
        store.save(&list).unwrap();
        drop(store);

        let read = opened(home.path()).1;

        assert_eq!(read, list);
        assert_eq!(read.sessions.conversation(tab), Some("abc-1"));
    }

    #[test]
    fn who_spawned_a_terminal_survives_a_restart_and_older_lists_still_load() {
        let home = tempfile::tempdir().unwrap();
        fs::write(
            home.path().join("terminals.json"),
            r#"{"version":1,"list":"l","last_id":1,"last_tab":1,"visible":null,"sessions":[
                {"id":1,"name":"api","cwd":"/w/api","active":1,"last_number":1,
                 "tabs":[{"id":1,"number":1,"state":"live","exit":null}]}]}"#,
        )
        .unwrap();
        let (store, mut list) = opened(home.path());
        assert_eq!(list.sessions.get(1).unwrap().spawned_by(), None);
        let worker = list.sessions.create(Path::new("/w/feat"));
        list.sessions.set_spawner(worker, 1);
        store.save(&list).unwrap();
        drop(store);

        let read = opened(home.path()).1;

        assert_eq!(read, list);
        assert_eq!(read.sessions.orchestrator(worker), Some(1));
    }

    #[test]
    fn the_choice_not_to_be_asked_survives_a_restart() {
        let home = tempfile::tempdir().unwrap();
        let (store, mut list) = opened(home.path());
        assert!(!list.close_without_asking);
        list.close_without_asking = true;
        store.save(&list).unwrap();
        drop(store);

        assert!(opened(home.path()).1.close_without_asking);
    }

    #[test]
    fn only_one_window_holds_the_list() {
        let home = tempfile::tempdir().unwrap();
        let first = opened(home.path());
        assert!(matches!(Store::open(home.path()), Err(OpenError::Locked)));
        drop(first);
        assert!(Store::open(home.path()).is_ok());
    }

    #[test]
    fn closing_the_list_frees_it_even_while_a_copy_of_its_descriptor_lives() {
        let home = tempfile::tempdir().unwrap();
        let (store, _) = opened(home.path());
        // What a `fork` on another thread leaves behind until its `exec`.
        let copy = store._lock.0.try_clone().unwrap();
        drop(store);

        assert!(Store::open(home.path()).is_ok());
        drop(copy);
    }

    #[test]
    fn an_unreadable_list_is_reported_and_left_as_it_was() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("terminals.json");
        fs::write(&path, "{\"version\":99}").unwrap();

        assert!(matches!(
            Store::open(home.path()),
            Err(OpenError::Failed(_))
        ));
        assert_eq!(fs::read_to_string(path).unwrap(), "{\"version\":99}");
    }
}
