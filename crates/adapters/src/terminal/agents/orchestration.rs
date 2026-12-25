//! Asking the service to open workers, and hearing from them.
use super::{Env, Error, ask, wire};
use crate::platform::{self, Folder};
use pr00fview_core::domain::agent::Activity;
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
}

const REFUSALS: [(Refused, &str); 5] = [
    (Refused::NoWindow, "window"),
    (Refused::UnknownSender, "sender"),
    (Refused::UnsafePath, "path"),
    (Refused::NotSpawned, "unspawned"),
    (Refused::TooLong, "long"),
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
    json!({"is": "news", "reports": reports, "workers": workers})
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
    Ok(News { reports, workers })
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
