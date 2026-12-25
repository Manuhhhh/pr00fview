//! The workers an agent spawned: what to type in the shell of each, what they report and how
//! they are doing.
use super::*;
use crate::terminal::agents::{Worker, WorkerState};

/// A terminal asked for on behalf of an agent. Its folder is its identity until it starts.
pub(super) struct Spawned {
    list: String,
    spawner: u64,
    folder: PathBuf,
    /// What is typed once its shell starts.
    line: Option<String>,
    tab: Option<u64>,
    /// Whether what it does now was already told to who spawned it.
    told: Option<WorkerState>,
}

/// What waits for the terminal that spawned the workers.
pub(super) struct Report {
    list: String,
    to: u64,
    folder: PathBuf,
    text: String,
}

/// The command that starts `agent` on the task of `file`, or `None` when the path could be read
/// as something else by any of the shells a terminal may run.
fn line(agent: Agent, file: &Path) -> Option<String> {
    let file = file.to_str()?;
    let unsafe_in_quotes = |c: char| c.is_control() || "\"'$`%!^".contains(c);
    if file.contains(unsafe_in_quotes) {
        return None;
    }
    let command = match agent {
        Agent::Codex => Agent::Codex.command(),
        // The others take no first prompt this way.
        _ => Agent::ClaudeCode.command(),
    };
    Some(format!(
        "{command} \"Read {file} and do the task it describes.\""
    ))
}

impl Service {
    /// Why a worker of `from` cannot be opened now.
    pub(super) fn ready(&self, list: &str, from: u64) -> Result<(), agents::Refused> {
        let sender = self.terminals.get(&(list.to_owned(), from));
        if !sender.is_some_and(|t| t.state == TabState::Live) {
            return Err(agents::Refused::UnknownSender);
        }
        let shown = self.clients.values().any(|c| c.window && c.list == list);
        match shown {
            true => Ok(()),
            false => Err(agents::Refused::NoWindow),
        }
    }

    /// Asks the window to list a terminal in `folder`, to be started on the task of `task`.
    pub(super) fn spawn_worker(
        &mut self,
        list: &str,
        from: u64,
        folder: PathBuf,
        task: &Path,
    ) -> Result<(), agents::Refused> {
        self.ready(list, from)?;
        let sender = self.terminals.get(&(list.to_owned(), from));
        let agent = sender.and_then(|t| t.presence).map(|p| p.agent);
        let line =
            line(agent.unwrap_or(Agent::ClaudeCode), task).ok_or(agents::Refused::UnsafePath)?;
        let name = folder.file_name().unwrap_or(folder.as_os_str());
        let name = name.to_string_lossy().into_owned();
        self.spawned
            .retain(|s| s.list != list || s.folder != folder);
        self.spawned.push(Spawned {
            list: list.to_owned(),
            spawner: from,
            folder: folder.clone(),
            line: Some(line),
            tab: None,
            told: None,
        });
        self.announce(list, &Update::Spawn { folder, name });
        Ok(())
    }

    /// Types its command in a terminal that was spawned, once its shell started.
    pub(super) fn start_spawned(&mut self, name: &Name, cwd: &Path) {
        let waiting = self
            .spawned
            .iter_mut()
            .find(|s| s.list == name.0 && s.folder == cwd && s.line.is_some());
        let Some(spawned) = waiting else {
            return;
        };
        let Some(mut line) = spawned.line.take() else {
            return;
        };
        spawned.tab = Some(name.1);
        line.push('\r');
        if let Some(terminal) = self.terminals.get_mut(name) {
            // A full queue is that of a shell that just started: there is room.
            let _ = terminal.input.try_send(line.into_bytes());
            terminal.typed = Instant::now();
        }
    }

    pub(super) fn report(
        &mut self,
        list: &str,
        from: u64,
        text: &str,
    ) -> Result<(), agents::Refused> {
        if text.len() > MAX_MESSAGE {
            return Err(agents::Refused::TooLong);
        }
        let spawned = self
            .spawned
            .iter_mut()
            .find(|s| s.list == list && s.tab == Some(from))
            .ok_or(agents::Refused::NotSpawned)?;
        // Its turn ending after this says nothing new.
        spawned.told = Some(WorkerState::Running(Some(Activity::Done)));
        self.reports.push(Report {
            list: list.to_owned(),
            to: spawned.spawner,
            folder: spawned.folder.clone(),
            text: clean(text),
        });
        Ok(())
    }

    /// The reports for `from`, taken, and its workers. One that is gone is told once.
    pub(super) fn news(&mut self, list: &str, from: u64) -> agents::News {
        let (mine, others): (Vec<_>, Vec<_>) = std::mem::take(&mut self.reports)
            .into_iter()
            .partition(|r| r.list == list && r.to == from);
        self.reports = others;
        let terminals = &self.terminals;
        let mut workers = Vec::new();
        self.spawned.retain_mut(|spawned| {
            if spawned.list != list || spawned.spawner != from {
                return true;
            }
            let state = match spawned.tab {
                None => WorkerState::Starting,
                Some(tab) => terminals
                    .get(&(spawned.list.clone(), tab))
                    .filter(|t| t.state == TabState::Live)
                    .map_or(WorkerState::Gone, |t| {
                        WorkerState::Running(t.presence.and_then(|p| p.activity))
                    }),
            };
            let waits = matches!(
                state,
                WorkerState::Gone
                    | WorkerState::Running(Some(
                        Activity::AwaitingReply | Activity::Error | Activity::Done
                    ))
            );
            let fresh = waits && spawned.told != Some(state);
            spawned.told = Some(state);
            workers.push(Worker {
                folder: spawned.folder.clone(),
                tab: spawned.tab,
                state,
                fresh,
            });
            state != WorkerState::Gone
        });
        agents::News {
            reports: mine.into_iter().map(|r| (r.folder, r.text)).collect(),
            workers,
        }
    }
}
