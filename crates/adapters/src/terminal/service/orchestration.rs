//! The workers an agent spawned: what to type in the shell of each, what they report and how
//! they are doing.
use super::*;
use crate::terminal::agents::{Worker, WorkerState};

/// How long a window has to start a terminal it was asked for. Past it, nothing is typed.
const START_WITHIN: Duration = Duration::from_secs(30);

/// A terminal asked for on behalf of an agent. Its folder is its identity until it starts.
pub(super) struct Spawned {
    list: String,
    spawner: u64,
    folder: PathBuf,
    /// What is typed once its shell starts.
    line: Option<String>,
    asked: Instant,
    /// The end of its turn says nothing its report did not.
    reported: bool,
    tab: Option<u64>,
    /// It came to need attention, or its agent left, and who spawned it was not told yet.
    unheard: bool,
    /// Its agent left and no other came: the shell alone stays.
    left: bool,
}

impl Spawned {
    /// Forgets the command of a terminal that did not start: whoever opens that folder later
    /// did not ask for it.
    fn give_up(&mut self, now: Instant) {
        if now.duration_since(self.asked) > START_WITHIN {
            self.line = None;
        }
    }
}

/// What waits for the terminal that spawned the workers.
pub(super) struct Report {
    list: String,
    to: u64,
    folder: PathBuf,
    text: String,
    /// Its arrival was already typed to whoever it waits for.
    told: bool,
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
            asked: Instant::now(),
            reported: false,
            tab: None,
            unheard: false,
            left: false,
        });
        let spawner = Some(from);
        self.announce(
            list,
            &Update::Spawn {
                folder,
                name,
                spawner,
            },
        );
        Ok(())
    }

    /// Whether a worker of `from` could be opened on the task of `task`. Asked before
    /// anything is created for it.
    pub(super) fn ready_for(
        &self,
        list: &str,
        from: u64,
        task: &Path,
    ) -> Result<(), agents::Refused> {
        self.ready(list, from)?;
        line(Agent::ClaudeCode, task)
            .map(drop)
            .ok_or(agents::Refused::UnsafePath)
    }

    /// The terminal asked for in `cwd` could not be started.
    pub(super) fn fail_spawned(&mut self, list: &str, cwd: &Path) {
        for spawned in &mut self.spawned {
            if spawned.list == list && spawned.folder == cwd {
                spawned.line = None;
            }
        }
    }

    /// Types its command in a terminal that was spawned, once its shell started.
    pub(super) fn start_spawned(&mut self, name: &Name, cwd: &Path) {
        let now = Instant::now();
        self.spawned.iter_mut().for_each(|s| s.give_up(now));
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

    /// The agent of a terminal came, left or came to do something else. Noted when it happens,
    /// not when somebody asks: what nobody saw must not be told as something else.
    pub(super) fn note_worker(
        &mut self,
        name: &Name,
        before: Option<Presence>,
        after: Option<Presence>,
    ) {
        let worker = self
            .spawned
            .iter_mut()
            .find(|s| s.list == name.0 && s.tab == Some(name.1));
        let Some(worker) = worker else {
            return;
        };
        worker.left = after.is_none() && (worker.left || before.is_some());
        if before.is_some() && after.is_none() {
            worker.unheard = true;
            worker.reported = false;
            return;
        }
        let activity = after.and_then(|p| p.activity);
        if activity == before.and_then(|p| p.activity) {
            return;
        }
        match activity {
            // The end of the turn that reported says nothing new.
            Some(Activity::Done) => {
                worker.unheard = !worker.reported;
                worker.reported = false;
            }
            // An error ends the turn too: the next one is news.
            Some(Activity::Error) => {
                worker.unheard = true;
                worker.reported = false;
            }
            Some(Activity::AwaitingReply) => worker.unheard = true,
            Some(Activity::Working) => worker.unheard = false,
            // Saying nothing does not take back what was not heard.
            None => {}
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
        spawned.reported = true;
        self.reports.push(Report {
            list: list.to_owned(),
            to: spawned.spawner,
            folder: spawned.folder.clone(),
            text: clean(text),
            told: false,
        });
        Ok(())
    }

    /// Tells who spawned a worker that a report waits, by submitting a fixed line in its
    /// prompt: nothing a worker wrote is in it. Only once its turn is over and nothing the user
    /// may not have sent is there, because Enter would send it or answer a question.
    pub(super) fn tell_reports(&mut self) {
        for index in 0..self.reports.len() {
            let report = &self.reports[index];
            if report.told {
                continue;
            }
            let name = (report.list.clone(), report.to);
            if !self.idle(&name) {
                continue;
            }
            // What the last look saw may be over.
            self.probe(&name);
            if !self.idle(&name) {
                continue;
            }
            let folder = self.reports[index].folder.display().to_string();
            let folder: String = folder.chars().filter(|c| !c.is_control()).collect();
            let line = format!(
                "[Pr00fview] The worker in {folder} reported. \
                 Run pr00fview --agents wait to read it."
            );
            let Some(terminal) = self.terminals.get_mut(&name) else {
                continue;
            };
            let mut bytes = encode_paste(&line, true);
            bytes.push(b'\r');
            if terminal.input.try_send(bytes).is_ok() {
                // Until its next turn starts, another line would land on this one.
                terminal.draft = Some(Draft::Submitted);
                self.reports[index].told = true;
                if terminal.emulator.follow_input() {
                    self.redraw(&name);
                }
            }
        }
    }

    /// Whether a line can be submitted to the agent of a terminal.
    fn idle(&self, name: &Name) -> bool {
        self.terminals.get(name).is_some_and(|t| {
            t.state == TabState::Live
                && t.presence.and_then(|p| p.activity) == Some(Activity::Done)
                && t.draft.is_none()
                && t.emulator.bracketed_paste()
        })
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
            spawned.give_up(Instant::now());
            let state = match spawned.tab {
                None if spawned.line.is_some() => WorkerState::Starting,
                None => WorkerState::Gone,
                Some(tab) => terminals
                    .get(&(spawned.list.clone(), tab))
                    .filter(|t| t.state == TabState::Live)
                    .map_or(WorkerState::Gone, |t| match t.presence {
                        None if spawned.left => WorkerState::Left,
                        presence => WorkerState::Running(presence.and_then(|p| p.activity)),
                    }),
            };
            // One that is gone is listed once, so it is always news.
            let fresh = std::mem::take(&mut spawned.unheard) || state == WorkerState::Gone;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_nobody_started_in_time_is_forgotten() {
        let asked = Instant::now();
        let mut spawned = Spawned {
            list: "l".into(),
            spawner: 1,
            folder: "/w".into(),
            line: Some("claude".into()),
            asked,
            reported: false,
            tab: None,
            unheard: false,
            left: false,
        };
        spawned.give_up(asked + START_WITHIN);
        assert!(spawned.line.is_some());
        spawned.give_up(asked + START_WITHIN + Duration::from_secs(1));
        assert!(spawned.line.is_none());
    }
}
