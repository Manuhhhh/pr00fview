//! Asking the service to open workers, hearing from them and closing them.
use super::{Env, Error, ask, wire};
use crate::platform::{self, Folder};
use crate::terminal::wire::{decode_entries, encode_entries};
use pr00fview_core::{
    domain::{
        agent::{
            AI_PREFERENCE, Activity, AiFeature, INSTRUCTIONS_FILE, MAX_INSTRUCTIONS,
            ORCHESTRATOR_FILE,
        },
        commands::Limit,
    },
    ports::terminal::CommandEntry,
};
use serde_json::{Value, json};
use std::{
    io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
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
    /// The user turned off declared commands.
    CommandsOff,
    /// The folder, label or command cannot be shown as it would run.
    InvalidCommand,
    /// No more commands can be declared.
    TooManyCommands,
    UnknownCommand,
    /// The user did not say yes to this command yet.
    NotApproved,
    /// It is already queued or running.
    BusyCommand,
    /// Neither the caller nor a worker of its asked for that run.
    NotYourCommand,
    /// The selected agent profile cannot be read.
    Profile,
}

const REFUSALS: [(Refused, &str); 19] = [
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
    (Refused::CommandsOff, "commandsoff"),
    (Refused::InvalidCommand, "invalidcommand"),
    (Refused::TooManyCommands, "toomany"),
    (Refused::UnknownCommand, "nocommand"),
    (Refused::NotApproved, "unapproved"),
    (Refused::BusyCommand, "busy"),
    (Refused::NotYourCommand, "notyours"),
    (Refused::Profile, "profile"),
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
    /// For how long its agent has done what `state` says.
    pub since: Duration,
}

/// Most processes told of one agent.
#[cfg_attr(windows, allow(dead_code))]
pub(crate) const MAX_PROCESSES: usize = 40;

pub use pr00fview_core::ports::terminal::{Process, Processes as Commands};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkerStatus {
    pub folder: PathBuf,
    pub tab: Option<u64>,
    pub state: WorkerState,
    /// For how long its agent has done what `state` says.
    pub since: Option<Duration>,
    /// Since its terminal last printed something.
    pub quiet: Option<Duration>,
    pub commands: Commands,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct News {
    /// The folder of each worker that reported, with what it said.
    pub reports: Vec<(PathBuf, String)>,
    /// The folders of the workers that ended without reporting, not yet heard of.
    pub silent: Vec<PathBuf>,
    pub workers: Vec<Worker>,
    /// How many of its workers [`close`] would close without being named.
    pub closable: usize,
    /// Commands it judges that just passed their limit. They go on until stopped.
    pub overdue: Vec<CommandEntry>,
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

pub(super) fn done(answer: &Value) -> Result<(), Error> {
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
                "since": w.since.as_secs(),
            })
        })
        .collect();
    let overdue = encode_entries("overdue", &news.overdue, Limit::default());
    json!({
        "is": "news", "reports": reports,
        "silent": news.silent.iter().map(|f| f.to_string_lossy()).collect::<Vec<_>>(), "workers": workers, "closable": news.closable,
        "overdue": overdue["entries"],
    })
}

/// The terminals of a list other than the one asking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub open: usize,
    /// Those whose agent is in a turn, or is about to start.
    pub working: usize,
}

impl std::fmt::Display for Counts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { open, working } = self;
        write!(f, "Other terminals: {open} open, {working} working.")
    }
}

pub(crate) fn encode_spawned(done: Result<Counts, Refused>) -> Value {
    let counts = match done {
        Ok(counts) => counts,
        Err(why) => return encode_refused("spawned", Err(why)),
    };
    json!({"is": "spawned", "refused": null, "open": counts.open, "working": counts.working})
}

/// `None` from a service that did not count them.
fn read_counts(answer: &Value) -> Option<Counts> {
    let count = |name: &str| Some(answer[name].as_u64()? as usize);
    Some(Counts {
        open: count("open")?,
        working: count("working")?,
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

fn seconds(value: &Value) -> Option<Duration> {
    value.as_u64().map(Duration::from_secs)
}

pub(crate) fn commands_value(commands: &Commands) -> Value {
    match commands {
        Commands::Unavailable => json!("unavailable"),
        Commands::NoAgent => json!("nobody"),
        Commands::Running {
            list,
            helpers,
            more,
        } => {
            let list: Vec<Value> = list
                .iter()
                .map(|p| json!([p.depth, p.command, p.elapsed.as_secs(), p.cpu.as_secs()]))
                .collect();
            json!({"list": list, "helpers": helpers, "more": more})
        }
    }
}

pub(crate) fn read_commands(value: &Value) -> Commands {
    if value == "nobody" {
        return Commands::NoAgent;
    }
    let Some(list) = value["list"].as_array() else {
        return Commands::Unavailable;
    };
    let list = list
        .iter()
        .filter_map(|p| {
            Some(Process {
                depth: p[0].as_u64()? as usize,
                command: p[1].as_str()?.into(),
                elapsed: seconds(&p[2])?,
                cpu: seconds(&p[3])?,
            })
        })
        .collect();
    let helpers = value["helpers"].as_u64().unwrap_or(0) as usize;
    let more = value["more"].as_u64().unwrap_or(0) as usize;
    Commands::Running {
        list,
        helpers,
        more,
    }
}

pub(crate) fn encode_status(done: Result<Vec<WorkerStatus>, Refused>) -> Value {
    let workers = match done {
        Ok(workers) => workers,
        Err(why) => return encode_refused("status", Err(why)),
    };
    let workers: Vec<Value> = workers
        .iter()
        .map(|w| {
            json!({
                "folder": w.folder.to_string_lossy(), "tab": w.tab,
                "state": state_value(w.state),
                "since": w.since.map(|d| d.as_secs()),
                "quiet": w.quiet.map(|d| d.as_secs()),
                "commands": commands_value(&w.commands),
            })
        })
        .collect();
    json!({"is": "status", "workers": workers})
}

/// How the workers of this terminal are and what they run: the one in `folder`, or without it
/// all of them. It takes no news and stops nothing.
pub fn status(env: &Env, folder: Option<&Path>) -> Result<Vec<WorkerStatus>, Error> {
    let question = |from| {
        json!({
            "do": "status", "from": from,
            "folder": folder.map(|f| f.to_string_lossy()),
        })
    };
    let (_, answer) = ask(env, question, "status")?;
    done(&answer)?;
    let workers = answer["workers"].as_array();
    Ok(workers
        .into_iter()
        .flatten()
        .filter_map(|w| {
            Some(WorkerStatus {
                folder: w["folder"].as_str()?.into(),
                tab: w["tab"].as_u64(),
                state: read_state(&w["state"]),
                since: seconds(&w["since"]),
                quiet: seconds(&w["quiet"]),
                commands: read_commands(&w["commands"]),
            })
        })
        .collect())
}

/// Whether the service would open a worker now. Asked before anything is created.
pub fn ready(env: &Env, task: &Path) -> Result<(), Error> {
    let question = |from| json!({"do": "ready", "from": from, "task": task.to_string_lossy()});
    let (_, answer) = ask(env, question, "ready")?;
    done(&answer)
}

/// Opens a worker in `folder`, started on the task written in `task`.
pub fn spawn(env: &Env, folder: &Path, task: &Path) -> Result<Option<Counts>, Error> {
    let question = |from| {
        json!({
            "do": "spawn", "from": from,
            "folder": folder.to_string_lossy(), "task": task.to_string_lossy(),
        })
    };
    let (_, answer) = ask(env, question, "spawned")?;
    done(&answer)?;
    Ok(read_counts(&answer))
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
    let silent = list("silent")
        .iter()
        .filter_map(|f| Some(f.as_str()?.into()))
        .collect();
    let workers = list("workers")
        .iter()
        .filter_map(|w| {
            Some(Worker {
                folder: w["folder"].as_str()?.into(),
                tab: w["tab"].as_u64(),
                state: read_state(&w["state"]),
                fresh: w["fresh"].as_bool()?,
                since: seconds(&w["since"]).unwrap_or_default(),
            })
        })
        .collect();
    let closable = answer["closable"].as_u64().unwrap_or(0) as usize;
    Ok(News {
        reports,
        silent,
        workers,
        closable,
        overdue: decode_entries(&answer["overdue"]),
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
    instructions_in(&crate::preferences::config_dir()?, INSTRUCTIONS_FILE)
}

/// [`worker_instructions`], or nothing when the user turned sending them off.
pub fn instructions_to_send() -> io::Result<Option<String>> {
    let config = crate::preferences::config_dir()?;
    sent_in(&config, AiFeature::Instructions, INSTRUCTIONS_FILE)
}

/// Like [`worker_instructions`], for whoever orchestrates:
/// `pr00fview/orchestrator-instructions.md`.
pub fn orchestrator_instructions() -> io::Result<Option<String>> {
    instructions_in(&crate::preferences::config_dir()?, ORCHESTRATOR_FILE)
}

/// [`orchestrator_instructions`], or nothing when the user turned sending them off.
pub fn orchestrator_instructions_to_send() -> io::Result<Option<String>> {
    let config = crate::preferences::config_dir()?;
    sent_in(
        &config,
        AiFeature::OrchestratorInstructions,
        ORCHESTRATOR_FILE,
    )
}

fn sent_in(config: &Path, feature: AiFeature, name: &str) -> io::Result<Option<String>> {
    match enabled_in(config, feature)? {
        true => instructions_in(config, name),
        false => Ok(None),
    }
}

fn instructions_in(config: &Path, name: &str) -> io::Result<Option<String>> {
    let file = config.join("pr00fview").join(name);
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
        let read = || instructions_in(config.path(), INSTRUCTIONS_FILE);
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
        let sent = || sent_in(config.path(), AiFeature::Instructions, INSTRUCTIONS_FILE);
        assert_eq!(sent().unwrap().as_deref(), Some("Skip reviews."));
        std::fs::write(folder.join("ai"), "instructions=off\n").unwrap();
        assert_eq!(sent().unwrap(), None);
        // The text stays to be edited.
        assert!(
            instructions_in(config.path(), INSTRUCTIONS_FILE)
                .unwrap()
                .is_some()
        );
        std::fs::write(
            folder.join("worker-instructions.md"),
            "x".repeat(MAX_INSTRUCTIONS + 1),
        )
        .unwrap();
        assert_eq!(sent().unwrap(), None);
    }

    #[test]
    fn orchestrators_have_their_own_file_and_switch() {
        let config = tempfile::tempdir().unwrap();
        let folder = config.path().join("pr00fview");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join(INSTRUCTIONS_FILE), "For workers.").unwrap();
        std::fs::write(folder.join("orchestrator-instructions.md"), "Ask first.\n").unwrap();
        let sent = || {
            let feature = AiFeature::OrchestratorInstructions;
            sent_in(config.path(), feature, ORCHESTRATOR_FILE).unwrap()
        };
        assert_eq!(sent().as_deref(), Some("Ask first."));
        std::fs::write(folder.join("ai"), "instructions=off").unwrap();
        assert!(sent().is_some());
        std::fs::write(folder.join("ai"), "orchestrator-instructions=off").unwrap();
        assert_eq!(sent(), None);
    }
}
