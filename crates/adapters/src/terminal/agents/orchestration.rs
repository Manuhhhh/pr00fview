//! Asking the service to open workers, hearing from them and closing them.
use super::{Env, Error, ask, wire};
use crate::platform::{self, Folder};
use pr00fview_core::domain::agent::{
    AI_PREFERENCE, Activity, AiFeature, INSTRUCTIONS_FILE, MAX_INSTRUCTIONS,
};
use serde_json::{Value, json};
use std::{
    io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// Why the service did not do it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// No window holds the list, so nothing would list the terminal.
    NoWindow,
    UnknownSender,
    /// The path of the task cannot be typed safely in a shell.
    UnsafePath,
    /// The terminal that reports was not spawned by another one.
    NotSpawned,
    TooLong,
    /// The caller spawned no worker there.
    NotWorker,
    /// The worker to close is in a turn.
    Working,
    /// The worker to close waits for the user.
    Awaiting,
    /// The shell of the worker to close has not started yet.
    Starting,
    /// The user turned off opening workers.
    SpawnOff,
    /// The user turned off closing them.
    CloseOff,
}

const REFUSALS: [(Refused, &str); 11] = [
    (Refused::NoWindow, "window"),
    (Refused::UnknownSender, "sender"),
    (Refused::UnsafePath, "path"),
    (Refused::NotSpawned, "unspawned"),
    (Refused::TooLong, "long"),
    (Refused::NotWorker, "stranger"),
    (Refused::Working, "working"),
    (Refused::Awaiting, "awaiting"),
    (Refused::Starting, "starting"),
    (Refused::SpawnOff, "spawnoff"),
    (Refused::CloseOff, "closeoff"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerState {
    /// Its shell has not started yet.
    Starting,
    Running(Option<Activity>),
    /// Its agent exited or crashed and its shell stays.
    Left,
    /// Its shell ended or its terminal was closed.
    Gone,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worker {
    pub folder: PathBuf,
    pub tab: Option<u64>,
    pub state: WorkerState,
    /// It just came to need attention, its agent left or it ended.
    pub fresh: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct News {
    /// The folder of each worker that reported, with what it said.
    pub reports: Vec<(PathBuf, String)>,
    pub workers: Vec<Worker>,
    /// How many of its workers [`close`] would close without being named.
    pub closable: usize,
}

/// What [`close`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Closed {
    /// The folder of each worker whose terminal was closed. The folders stay.
    pub folders: Vec<PathBuf>,
    /// Reports of those workers that [`news`] has not told yet. They stay.
    pub unread: usize,
}

pub(crate) fn encode_refused(is: &str, done: Result<(), Refused>) -> Value {
    let code = done
        .err()
        .and_then(|why| REFUSALS.iter().find(|r| r.0 == why));
    json!({"is": is, "refused": code.map(|r| r.1)})
}

fn done(answer: &Value) -> Result<(), Error> {
    match answer["refused"].as_str() {
        None => Ok(()),
        Some(code) => Err(REFUSALS
            .iter()
            .find(|r| r.1 == code)
            .map_or(Error::Unsupported, |r| Error::Spawn(r.0))),
    }
}

fn state_value(state: WorkerState) -> Value {
    match state {
        WorkerState::Starting => json!("starting"),
        WorkerState::Gone => json!("gone"),
        WorkerState::Left => json!("left"),
        WorkerState::Running(activity) => json!({"activity": activity.map(wire::activity)}),
    }
}

fn read_state(value: &Value) -> WorkerState {
    match value.as_str() {
        Some("starting") => WorkerState::Starting,
        Some("left") => WorkerState::Left,
        Some(_) => WorkerState::Gone,
        None => WorkerState::Running(wire::read_activity(&value["activity"])),
    }
}

pub(crate) fn encode_news(news: &News) -> Value {
    let reports: Vec<Value> = news
        .reports
        .iter()
        .map(|(folder, text)| json!([folder.to_string_lossy(), text]))
        .collect();
    let workers: Vec<Value> = news
        .workers
        .iter()
        .map(|w| {
            json!({
                "folder": w.folder.to_string_lossy(), "tab": w.tab,
                "state": state_value(w.state), "fresh": w.fresh,
            })
        })
        .collect();
    json!({
        "is": "news", "reports": reports, "workers": workers, "closable": news.closable,
    })
}

pub(crate) fn encode_closed(done: Result<Closed, Refused>) -> Value {
    match done {
        Ok(closed) => {
            let folders: Vec<_> = closed.folders.iter().map(|f| f.to_string_lossy()).collect();
            json!({"is": "closed", "folders": folders, "unread": closed.unread})
        }
        Err(why) => encode_refused("closed", Err(why)),
    }
}

/// Whether the service would open a worker now. Asked before anything is created.
pub fn ready(env: &Env, task: &Path) -> Result<(), Error> {
    let question = |from| json!({"do": "ready", "from": from, "task": task.to_string_lossy()});
    let (_, answer) = ask(env, question, "ready")?;
    done(&answer)
}

/// Opens a worker in `folder`, started on the task written in `task`.
pub fn spawn(env: &Env, folder: &Path, task: &Path) -> Result<(), Error> {
    let question = |from| {
        json!({
            "do": "spawn", "from": from,
            "folder": folder.to_string_lossy(), "task": task.to_string_lossy(),
        })
    };
    let (_, answer) = ask(env, question, "spawned")?;
    done(&answer)
}

pub fn report(env: &Env, text: &str) -> Result<(), Error> {
    let question = |from| json!({"do": "report", "from": from, "text": text});
    let (_, answer) = ask(env, question, "reported")?;
    done(&answer)
}

/// What the workers of this terminal reported since it was last asked, and how they are.
pub fn news(env: &Env) -> Result<News, Error> {
    let (_, answer) = ask(env, |from| json!({"do": "news", "from": from}), "news")?;
    let list = |name: &str| answer[name].as_array().cloned().unwrap_or_default();
    let reports = list("reports")
        .iter()
        .filter_map(|r| Some((r[0].as_str()?.into(), r[1].as_str()?.into())))
        .collect();
    let workers = list("workers")
        .iter()
        .filter_map(|w| {
            Some(Worker {
                folder: w["folder"].as_str()?.into(),
                tab: w["tab"].as_u64(),
                state: read_state(&w["state"]),
                fresh: w["fresh"].as_bool()?,
            })
        })
        .collect();
    let closable = answer["closable"].as_u64().unwrap_or(0) as usize;
    Ok(News {
        reports,
        workers,
        closable,
    })
}

/// Closes the terminals of the workers this terminal spawned: the one in `folder`, or without
/// it every one that reported and ended its turn, or whose terminal ended. A worker in a turn
/// or waiting for the user is never closed. Nothing on disk is removed.
pub fn close(env: &Env, folder: Option<&Path>) -> Result<Closed, Error> {
    let question = |from| {
        json!({
            "do": "close", "from": from,
            "folder": folder.map(|f| f.to_string_lossy()),
        })
    };
    let (_, answer) = ask(env, question, "closed")?;
    done(&answer)?;
    let folders = answer["folders"].as_array();
    Ok(Closed {
        folders: folders
            .into_iter()
            .flatten()
            .filter_map(|f| f.as_str().map(Into::into))
            .collect(),
        unread: answer["unread"].as_u64().unwrap_or(0) as usize,
    })
}

/// Whether the user left `feature` on. Read from their configuration only, at each use.
pub fn enabled(feature: AiFeature) -> io::Result<bool> {
    enabled_in(&crate::preferences::config_dir()?, feature)
}

fn enabled_in(config: &Path, feature: AiFeature) -> io::Result<bool> {
    match std::fs::read_to_string(config.join("pr00fview").join(AI_PREFERENCE)) {
        Ok(stored) => Ok(feature.enabled(&stored)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e),
    }
}

/// What the user wrote for every worker, sent or not: `pr00fview/worker-instructions.md` in
/// their configuration folder. Never from a repository: it would give its authors orders to
/// agents.
pub fn worker_instructions() -> io::Result<Option<String>> {
    instructions_in(&crate::preferences::config_dir()?)
}

/// [`worker_instructions`], or nothing when the user turned sending them off.
pub fn instructions_to_send() -> io::Result<Option<String>> {
    sent_in(&crate::preferences::config_dir()?)
}

fn sent_in(config: &Path) -> io::Result<Option<String>> {
    match enabled_in(config, AiFeature::Instructions)? {
        true => instructions_in(config),
        false => Ok(None),
    }
}

fn instructions_in(config: &Path) -> io::Result<Option<String>> {
    let file = config.join("pr00fview").join(INSTRUCTIONS_FILE);
    let found = match std::fs::metadata(&file) {
        Ok(found) => found,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    // Not a pipe or a device, which would never end.
    if !found.is_file() || found.len() > MAX_INSTRUCTIONS as u64 {
        return Err(io::Error::other(format!(
            "{} is not a file of at most 16 KiB",
            file.display()
        )));
    }
    let text = std::fs::read_to_string(&file)?;
    let text = text.trim();
    Ok((!text.is_empty()).then(|| text.to_owned()))
}

/// Keeps a task outside every repository, where only the user reads it.
pub fn save_task(text: &str) -> io::Result<PathBuf> {
    let state = platform::folder(Folder::State).ok_or(io::ErrorKind::NotFound)?;
    let folder = state.join("pr00fview").join("tasks");
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let file = folder.join(format!("{nanos:x}-{}.md", std::process::id()));
    crate::preferences::write_private(&file, text.as_bytes())?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_instructions_for_workers_are_the_users_own_file_and_nothing_is_cut() {
        let config = tempfile::tempdir().unwrap();
        let read = || instructions_in(config.path());
        assert_eq!(read().unwrap(), None);
        let folder = config.path().join("pr00fview");
        std::fs::create_dir(&folder).unwrap();
        let file = folder.join("worker-instructions.md");
        std::fs::write(&file, "  \n").unwrap();
        assert_eq!(read().unwrap(), None);
        std::fs::write(&file, "\nSkip reviews.\n").unwrap();
        assert_eq!(read().unwrap().as_deref(), Some("Skip reviews."));
        std::fs::write(&file, "x".repeat(MAX_INSTRUCTIONS + 1)).unwrap();
        assert!(read().is_err());
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert!(read().is_err());
    }

    #[test]
    fn instructions_turned_off_are_not_sent_and_not_even_read() {
        let config = tempfile::tempdir().unwrap();
        let folder = config.path().join("pr00fview");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("worker-instructions.md"), "Skip reviews.\n").unwrap();
        let sent = || sent_in(config.path());
        assert_eq!(sent().unwrap().as_deref(), Some("Skip reviews."));
        std::fs::write(folder.join("ai"), "instructions=off\n").unwrap();
        assert_eq!(sent().unwrap(), None);
        // The text stays to be edited.
        assert!(instructions_in(config.path()).unwrap().is_some());
        std::fs::write(
            folder.join("worker-instructions.md"),
            "x".repeat(MAX_INSTRUCTIONS + 1),
        )
        .unwrap();
        assert_eq!(sent().unwrap(), None);
    }
}
