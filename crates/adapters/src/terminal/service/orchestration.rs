//! The workers an agent spawned: what to type in the shell of each, what they report, how
//! they are doing and closing them.
use super::*;
use crate::terminal::agents::{self, Commands, Worker, WorkerState, WorkerStatus};
use pr00fview_core::domain::agent::AiFeature;
use pr00fview_core::domain::profile::{self, Profile, Setup, Tuning};

/// Whether the user left `feature` on. A choice that cannot be read allows nothing.
pub(super) fn allowed(feature: AiFeature) -> bool {
    agents::enabled(feature).unwrap_or(false)
}

/// How long a window has to start a terminal it was asked for. Past it, nothing is typed.
const START_WITHIN: Duration = Duration::from_secs(30);

/// A terminal asked for on behalf of an agent. Its folder is its identity until it starts.
pub(super) struct Spawned {
    list: String,
    spawner: u64,
    folder: PathBuf,
    /// What is typed once its shell starts. While it is kept, the worker is yet to start.
    line: Option<String>,
    /// For a worker of an integrated chat, its agent and first prompt. Should that agent
    /// fail to run, the shell the window falls back to takes [`Self::line`].
    chat: Option<(Setup, String)>,
    asked: Instant,
    /// The end of its turn says nothing its report did not.
    reported: bool,
    tab: Option<u64>,
    /// It came to need attention, or its agent left, and who spawned it was not told yet.
    unheard: bool,
    /// Its agent left and no other came: the shell alone stays.
    left: bool,
    /// It reported at least once in its shell.
    delivered: bool,
    /// It was already said that it ended without reporting.
    noticed: bool,
    /// Its shell could not start: the window keeps a row the service holds nothing for.
    failed: bool,
    /// Its end was already listed; it is kept only to be closed.
    ended: bool,
}

impl Spawned {
    /// Forgets the command of a terminal that did not start: whoever opens that folder later
    /// did not ask for it.
    fn give_up(&mut self, now: Instant) {
        if now.duration_since(self.asked) > START_WITHIN {
            self.line = None;
        }
    }

    fn state(&self, terminals: &HashMap<Name, Terminal>, agents: &Chats) -> WorkerState {
        let Some(tab) = self.tab else {
            return match self.line {
                Some(_) => WorkerState::Starting,
                None => WorkerState::Gone,
            };
        };
        let name = (self.list.clone(), tab);
        if let Some(held) = agents.get(&name) {
            return match held.live() {
                true => WorkerState::Running(held.activity()),
                false => WorkerState::Gone,
            };
        }
        terminals
            .get(&name)
            .filter(|t| t.state == TabState::Live)
            .map_or(WorkerState::Gone, |t| match t.presence {
                None if self.left => WorkerState::Left,
                presence => WorkerState::Running(presence.and_then(|p| p.activity)),
            })
    }

    /// Whether the window may still list its terminal.
    fn listed(&self, terminals: &HashMap<Name, Terminal>, agents: &Chats) -> bool {
        self.failed
            || self.tab.is_some_and(|tab| {
                let name = (self.list.clone(), tab);
                terminals.contains_key(&name) || agents.contains_key(&name)
            })
    }

    /// Whether it can be closed without being named.
    fn finished(&self, terminals: &HashMap<Name, Terminal>, agents: &Chats) -> bool {
        match self.state(terminals, agents) {
            WorkerState::Gone => self.listed(terminals, agents),
            WorkerState::Left | WorkerState::Running(Some(Activity::Done | Activity::Error)) => {
                self.delivered
            }
            WorkerState::Starting | WorkerState::Running(_) => false,
        }
    }
}

type Chats = HashMap<Name, integrated::Integrated>;

/// Whether both name one folder, however they are written.
pub(super) fn same_folder(a: &Path, b: &Path) -> bool {
    a == b || std::fs::canonicalize(a).is_ok_and(|a| std::fs::canonicalize(b).is_ok_and(|b| a == b))
}

/// What waits for the terminal that spawned the workers.
pub(super) struct Report {
    list: String,
    to: u64,
    folder: PathBuf,
    /// What it reported; `None` when it ended without reporting.
    text: Option<String>,
    /// Its arrival reached whoever it waits for.
    told: super::integrated::Notice,
    /// A question of the chat it is for held it back.
    waited: bool,
}

impl Report {
    /// What is typed to tell of it. Nothing a worker wrote is in it.
    fn line(&self, others: agents::Counts) -> String {
        let folder = self.folder.display().to_string();
        let folder: String = folder.chars().filter(|c| !c.is_control()).collect();
        let what = match self.text {
            Some(_) => "reported",
            None => "finished without a report",
        };
        format!("[Pr00fview] Worker in {folder} {what}. Run pr00fview --agents wait. {others}")
    }
}

/// What an orchestrator wrote to its worker, until it can be submitted.
pub(super) struct Message {
    to: Name,
    /// The process it was written to: a later one of the same tab gets nothing.
    serial: u64,
    /// The process of the agent it was written to: without it, a shell would run the text,
    /// and another agent, even of its kind, was not written to.
    instance: pty::Front,
    text: String,
}

#[cfg(all(test, unix))]
impl Message {
    pub(super) fn new(to: Name, serial: u64, instance: pty::Front, text: &str) -> Self {
        Self {
            to,
            serial,
            instance,
            text: text.into(),
        }
    }
}

/// The command that starts `agent` on the task of `file`, or `None` when the path could be read
/// as something else by any of the shells a terminal may run.
/// The profile of the session, none when it has none. One that cannot be read or is no
/// longer in the file is an error, never silently another.
fn profile_of(name: &Name) -> io::Result<Option<Profile>> {
    let Some(stored) = remembered::session_profile(name)? else {
        return crate::profiles::active();
    };
    if stored.is_empty() {
        return Ok(None);
    }
    profile::chosen(&crate::profiles::load()?, &stored)
        .map(|chosen| chosen.cloned())
        .map_err(|_| io::ErrorKind::NotFound.into())
}

/// What the shell of a worker shows when it cannot run what its profile asks for.
const NOT_STARTED: &str =
    "echo 'Pr00fview did not start this worker: its profile cannot be applied in a terminal'";

fn line(agent: Agent, file: &Path) -> Option<String> {
    let file = file.to_str()?;
    let unsafe_in_quotes = |c: char| c.is_control() || "\"'$`%!^".contains(c);
    if file.contains(unsafe_in_quotes) {
        return None;
    }
    let command = match agent {
        Agent::Codex | Agent::ClaudeCode | Agent::Pi => agent.command().to_owned(),
        Agent::OpenCode => format!("{} --prompt", agent.command()),
        // It takes no first prompt this way.
        Agent::Antigravity => Agent::ClaudeCode.command().to_owned(),
    };
    Some(format!("{command} \"{}\"", task_prompt(Path::new(file))))
}

fn task_prompt(file: &Path) -> String {
    format!("Read {} and do the task it describes.", file.display())
}

// Fixed text only. No project data or terminal output is pasted as an instruction.
pub(super) const PLAN: &str = " [Pr00fview] For each user goal until parallel planning is off, \
    first run P task list and P status (expand P to pr00fview --agents before running). \
    Respect approvals and limits. Reuse tasks. Keep Tasks current even for internal subagents. \
    Queue builds, tests, lint, installs, benchmarks and anything heavy or over ~30 s. \
    P command list, P command set for missing commands, then P command run <label> --wait \
    with long timeout or in background. Quick work stays in shell. \
    Spawn workers only for two or more independent tasks of at least medium length. Do a \
    single task, small edits and conflicting work yourself, in turn, without a worker. Split \
    substantial work into independent tasks with disjoint files, clear deliverables and checks. Record dependencies with P task add \"<title>\" --after <number>. \
    Group parallel tasks via P task add \"<title>\" --batch <wave>. Avoid nested workers. \
    When two or more such approved tasks are ready and unclaimed, launch them concurrently, one branch and worktree each, \
    via P spawn <branch> \"<scope, checks and reporting>\" --task <number>, never git worktree \
    add. Other orchestrators may share this repo. Before using a worktree, spawning, switching \
    or merging, run pr00fview --agents and P worktree list. A folder where an agent you did not \
    spawn works is taken. Never edit, switch, merge or spawn there. Pick another branch and \
    worktree. In your own folder, do your own edits when no other agent works there, \
    and ask the user before switching or merging. Review reports via P wait. On each, check P task list and launch newly \
    unblocked work. Verify results before P task done <number>. Before merging a branch read its \
    diff and run its checks. Keep worktrees in use or with unmerged work. Once merged and \
    verified run P close <branch>, then P worktree remove <branch or folder> (never rm or git \
    worktree remove), then git branch -d <branch>, never -D. Before reporting completion check P \
    worktree list and git branch --merged, clean up this goal's leftovers and explain what you \
    kept and why. \
    Wait for a user goal. ";
const STOP_PLANNING: &str = " [Pr00fview] Parallel planning is off. Drop the standing \
    planning instruction. Leave workers and tasks intact. ";

/// A change of planning as it is written to the agent: turning it on carries what the user
/// wrote for orchestrators, on one line like the rest, so the chat folds all of it away.
pub(super) fn planning_note(note: &str) -> String {
    if note != PLAN {
        return note.to_owned();
    }
    match agents::orchestrator_instructions_to_send() {
        Ok(Some(text)) => {
            let lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
            let text = lines.collect::<Vec<_>>().join(" ");
            format!("{note}From the user, for the orchestrator: {text} ")
        }
        Ok(None) => note.to_owned(),
        Err(_) => format!("{note}The user's instructions for orchestrators cannot be read. "),
    }
}

fn refused_planning() -> Fault {
    Fault::Service("Parallel planning requires an agent with worker spawning enabled.".into())
}

impl Service {
    /// The agent that asks from `name`, in a terminal or integrated, while its tab runs:
    /// which one, when known, and the folder it works in.
    pub(super) fn sender(&self, name: &Name) -> Option<(Option<Agent>, Option<PathBuf>)> {
        if let Some(t) = self.terminals.get(name) {
            let agent = t.presence.map(|p| p.agent);
            return (t.state == TabState::Live).then(|| (agent, t.cwd()));
        }
        let held = self.agents.get(name).filter(|held| held.live())?;
        Some((Some(held.agent()), Some(held.cwd().to_owned())))
    }

    pub(super) fn planning_tabs(&self, list: &str) -> Update {
        let terminals = self
            .terminals
            .iter()
            .filter(|(_, t)| t.planning.is_some())
            .map(|(name, _)| name);
        let integrated = self
            .agents
            .iter()
            .filter(|(_, held)| held.planning && held.live())
            .map(|(name, _)| name);
        let mut tabs: Vec<u64> = terminals
            .chain(integrated)
            .filter(|name| name.0 == list)
            .map(|name| name.1)
            .collect();
        tabs.sort_unstable();
        Update::Planning(tabs)
    }

    pub(super) fn planning_on(&self, name: &Name) -> bool {
        let terminal = self.terminals.get(name);
        let integrated = self.agents.get(name);
        (terminal.is_some_and(|t| t.planning.is_some())
            || integrated.is_some_and(|held| held.planning))
            && allowed(AiFeature::Spawn)
    }

    /// A user gesture edits the draft. Only the user submits it with the goal.
    pub(super) fn set_planning(&mut self, id: u64, name: &Name, on: bool) {
        self.probe(name);
        let chat_worker = self.is_worker(name);
        if let Some(held) = self.agents.get_mut(name) {
            if held.planning == on {
                return;
            }
            if !held.live()
                || (on
                    && (chat_worker || remembered::was_worker(name) || !allowed(AiFeature::Spawn)))
            {
                self.send(id, &Update::Failed(refused_planning()));
                return;
            }
            held.planning = on;
            remembered::choose_planning(on);
            // Turned back before it was told, there is nothing to say.
            held.owed = match held.owed.take() {
                Some(_) => None,
                None => Some(if on { PLAN } else { STOP_PLANNING }),
            };
            self.announce(&name.0, &self.planning_tabs(&name.0));
            return;
        }
        let Some(terminal) = self.terminals.get(name) else {
            return;
        };
        if terminal.planning.is_some() == on {
            return;
        }
        let worker = self
            .spawned
            .iter()
            .any(|s| s.list == name.0 && s.tab == Some(name.1));
        let busy = terminal.presence.is_some_and(|p| {
            matches!(
                p.activity,
                Some(Activity::Working | Activity::AwaitingReply)
            )
        });
        let text = if on { PLAN } else { STOP_PLANNING };
        // At work, or over what the user is writing, it is written later.
        let busy = busy || !terminal.unwritten(self.quiet);
        let refused = worker
            || (on && !allowed(AiFeature::Spawn))
            || terminal.presence.is_none()
            || (!busy && self.leave(name, &planning_note(text)).is_err());
        if refused {
            self.send(id, &Update::Failed(refused_planning()));
            return;
        }
        if let Some(terminal) = self.terminals.get_mut(name) {
            // Turned back before it was written, there is nothing to say.
            terminal.planning_owed = match terminal.planning_owed.take() {
                Some(_) => None,
                None => terminal
                    .instance
                    .filter(|_| busy)
                    .map(|instance| (instance, text)),
            };
            terminal.planning = if on { terminal.instance } else { None };
        }
        self.announce(&name.0, &self.planning_tabs(&name.0));
    }

    /// Writes what a change of planning owes to the agents that are free again.
    pub(super) fn leave_planning(&mut self) {
        let owed: Vec<_> = self
            .terminals
            .iter()
            .filter_map(|(name, t)| Some((name.clone(), t.planning_owed?.1)))
            .collect();
        for (name, text) in owed {
            self.probe(&name);
            let free = self.terminals.get(&name).is_some_and(|t| {
                t.planning_owed.is_some_and(|owed| owed.1 == text)
                    && !matches!(t.presence.and_then(|p| p.activity), Some(Activity::Working))
                    && t.unwritten(self.quiet)
            });
            if free
                && self.leave(&name, &planning_note(text)).is_ok()
                && let Some(terminal) = self.terminals.get_mut(&name)
            {
                terminal.planning_owed = None;
            }
        }
    }

    /// Why a worker of `from` cannot be opened now.
    pub(super) fn ready(&self, list: &str, from: u64) -> Result<(), agents::Refused> {
        if !allowed(AiFeature::Spawn) {
            return Err(agents::Refused::SpawnOff);
        }
        if self.sender(&(list.to_owned(), from)).is_none() {
            return Err(agents::Refused::UnknownSender);
        }
        let shown = self.clients.values().any(|c| c.window && c.list == list);
        match shown {
            true => Ok(()),
            false => Err(agents::Refused::NoWindow),
        }
    }

    /// The folders of the workers whose terminals are yet to start.
    pub(super) fn awaited(&self) -> impl Iterator<Item = PathBuf> {
        let waiting = self.spawned.iter().filter(|s| s.line.is_some());
        waiting.map(|s| s.folder.clone())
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
        let agent = self
            .sender(&(list.to_owned(), from))
            .and_then(|sender| sender.0);
        // A profile is of integrated chats; a terminal gets a worker of its own agent.
        let role = match self.agents.get(&(list.to_owned(), from)) {
            Some(held) => {
                let chosen =
                    profile_of(&(list.to_owned(), from)).map_err(|_| agents::Refused::Profile)?;
                Some(profile::worker_of(chosen.as_ref(), held.agent()))
            }
            None => None,
        };
        let worker = role.as_ref().map(|role| role.agent).or(agent);
        let line = match role.as_ref().zip(agent).is_some_and(|(setup, own)| {
            !setup.tuning.is_default() || (setup.agent == Agent::Antigravity && own != setup.agent)
        }) {
            // Should the chat fail, a shell would run another model than the profile's.
            true => NOT_STARTED.to_owned(),
            false => line(worker.unwrap_or(Agent::ClaudeCode), task)
                .ok_or(agents::Refused::UnsafePath)?,
        };
        let chat = role.map(|role| (role, task_prompt(task)));
        let integrated = chat.as_ref().map(|chat| chat.0.agent);
        let name = folder.file_name().unwrap_or(folder.as_os_str());
        let name = name.to_string_lossy().into_owned();
        self.spawned
            .retain(|s| s.list != list || s.folder != folder);
        self.spawned.push(Spawned {
            list: list.to_owned(),
            spawner: from,
            folder: folder.clone(),
            line: Some(line),
            chat,
            asked: Instant::now(),
            reported: false,
            tab: None,
            unheard: false,
            left: false,
            delivered: false,
            noticed: false,
            failed: false,
            ended: false,
        });
        let spawner = Some(from);
        self.announce(
            list,
            &Update::Spawn {
                folder,
                name,
                spawner,
                agent: integrated,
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
    pub(super) fn fail_spawned(&mut self, name: &Name, cwd: &Path) {
        for spawned in &mut self.spawned {
            if spawned.list == name.0 && spawned.folder == cwd && spawned.line.take().is_some() {
                spawned.tab = Some(name.1);
                spawned.failed = true;
            }
        }
    }

    /// The first prompt of the chat that would be the worker waiting in `folder`.
    pub(super) fn awaited_chat(
        &mut self,
        list: &str,
        folder: &Path,
        agent: Agent,
    ) -> Option<(String, Tuning)> {
        let now = Instant::now();
        self.spawned.iter_mut().for_each(|s| s.give_up(now));
        let waits = |s: &&Spawned| s.list == list && s.folder == folder && s.line.is_some();
        let chat = self.spawned.iter().find(waits)?.chat.as_ref()?;
        (chat.0.agent == agent).then(|| (chat.1.clone(), chat.0.tuning.clone()))
    }

    /// The worker waiting in `folder` is the chat of this tab.
    pub(super) fn start_chat(&mut self, name: &Name, folder: &Path) {
        let waiting = self
            .spawned
            .iter_mut()
            .find(|s| s.list == name.0 && s.folder == folder && s.line.is_some());
        if let Some(spawned) = waiting {
            spawned.line = None;
            spawned.tab = Some(name.1);
        }
    }

    /// Whether what opens in `folder` is the worker some spawn waits for.
    pub(super) fn awaits_worker(&self, list: &str, folder: &Path) -> bool {
        let waits = |s: &Spawned| s.list == list && s.folder == folder && s.line.is_some();
        self.spawned.iter().any(waits)
    }

    /// Whether the tab of `name` was opened for a worker.
    pub(super) fn is_worker(&self, name: &Name) -> bool {
        self.spawned
            .iter()
            .any(|s| s.list == name.0 && s.tab == Some(name.1))
    }

    /// The tab that spawned the worker of `name`, while an agent there can be told.
    pub(super) fn orchestrator_of(&self, name: &Name) -> Option<u64> {
        let worker = self
            .spawned
            .iter()
            .find(|s| s.list == name.0 && s.tab == Some(name.1) && !s.left)?;
        let spawner = (name.0.clone(), worker.spawner);
        self.sender(&spawner)?.0.map(|_| spawner.1)
    }

    /// Gives the orchestrator what the user was writing to one of its workers.
    pub(super) fn relay(&mut self, name: &Name, text: &str) -> Result<(), Refusal> {
        if text.len() > MAX_MESSAGE {
            return Err(Refusal::TooLong);
        }
        let to = self.orchestrator_of(name).ok_or(Refusal::NoAgent)?;
        let folder = self
            .spawned
            .iter()
            .find(|s| s.list == name.0 && s.tab == Some(name.1))
            .map(|s| s.folder.display().to_string())
            .ok_or(Refusal::NoAgent)?;
        let folder: String = folder.chars().filter(|c| !c.is_control()).collect();
        let line = format!(
            "[Pr00fview] The user sent you this, written in the terminal of your worker {} \
             ({folder}): {}",
            name.1,
            clean(text)
        );
        let to = (name.0.clone(), to);
        if let Some(held) = self.agents.get(&to) {
            if !held.takes(&line) {
                return Err(Refusal::NotReady);
            }
            self.say_or_keep(&to, &line);
            return Ok(());
        }
        self.hold(to, line).map(drop)
    }

    /// Types its command in a terminal that was spawned, once its shell started.
    pub(super) fn start_spawned(&mut self, name: &Name, cwd: &Path) {
        let now = Instant::now();
        self.spawned.iter_mut().for_each(|s| s.give_up(now));
        // A shell started again in the tab of a worker is the user's doing: what was
        // reported or failed before says nothing about it.
        for spawned in &mut self.spawned {
            if spawned.list == name.0 && spawned.tab == Some(name.1) {
                spawned.delivered = false;
                spawned.noticed = false;
                spawned.failed = false;
            }
        }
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
        if self.queue_input(name, line.into_bytes())
            && let Some(terminal) = self.terminals.get_mut(name)
        {
            terminal.typed = Instant::now();
        }
    }

    /// The sounds of a terminal: its own when another one spawned it.
    pub(super) fn role(&self, name: &Name) -> Role {
        let spawned = |s: &Spawned| s.list == name.0 && s.tab == Some(name.1);
        match self.spawned.iter().any(spawned) {
            true => Role::Subagent,
            false => Role::Orchestrator,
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
            self.note_silent(name);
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
        if matches!(activity, Some(Activity::Done | Activity::Error)) {
            self.note_silent(name);
        }
    }

    /// Queues for its orchestrator, once, that the worker of `name` ended without having
    /// reported. It says nothing of how it went.
    pub(super) fn note_silent(&mut self, name: &Name) {
        let worker = self
            .spawned
            .iter_mut()
            .find(|s| s.list == name.0 && s.tab == Some(name.1));
        let Some(worker) = worker.filter(|w| !w.delivered && !w.noticed) else {
            return;
        };
        worker.noticed = true;
        let (to, folder) = (worker.spawner, worker.folder.clone());
        self.keep_report(name.0.clone(), to, folder, None);
    }

    /// A report that finds a permission or a question open has waited from the start:
    /// the user may answer before the next tick looks at it.
    fn keep_report(&mut self, list: String, to: u64, folder: PathBuf, text: Option<String>) {
        let chat = self.agents.get(&(list.clone(), to));
        let waited = chat.is_some_and(|held| held.asks());
        self.reports.push(Report {
            list,
            to,
            folder,
            text,
            told: Default::default(),
            waited,
        });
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
        spawned.delivered = true;
        let folder = spawned.folder.clone();
        let to = spawned.spawner;
        // It did report after all.
        self.reports
            .retain(|r| r.text.is_some() || r.list != list || r.folder != folder);
        self.keep_report(list.to_owned(), to, folder, Some(clean(text)));
        Ok(())
    }

    /// Tells who spawned a worker that a report waits, by submitting a fixed line in its
    /// prompt: nothing a worker wrote is in it. Only once its turn is over and its prompt is
    /// empty, because Enter would send what is there or answer a question.
    pub(super) fn tell_reports(&mut self) {
        for index in 0..self.reports.len() {
            let report = &self.reports[index];
            if report.told.get() {
                continue;
            }
            let name = (report.list.clone(), report.to);
            // A chat takes it during its turn too; a terminal only once it is over.
            let chat = self.agents.get(&name);
            if !chat.map_or_else(|| self.idle(&name), |held| held.accepts_notice()) {
                self.reports[index].waited |= chat.is_some_and(|held| held.asks());
                continue;
            }
            // Kept untold: turned on again, it is told.
            if !allowed(AiFeature::Notify) {
                return;
            }
            let line = self.reports[index].line(self.others(&name.0, name.1));
            let told = self.reports[index].told.clone();
            if self.agents.contains_key(&name) {
                self.notify_chat(&name, line, told, !self.reports[index].waited);
            } else if self.submit(&name, &line, None) {
                told.set(true);
            }
        }
    }

    /// How many terminals of `list` other than `but` are open, and how many at work. A
    /// worker yet to start counts as both: it has its task.
    pub(super) fn others(&self, list: &str, but: u64) -> agents::Counts {
        let waiting = self
            .spawned
            .iter()
            .filter(|s| s.list == list && s.line.is_some())
            .count();
        let mut counts = agents::Counts {
            open: waiting,
            working: waiting,
        };
        let terminals = self
            .terminals
            .iter()
            .filter(|(_, t)| t.state == TabState::Live)
            .map(|(name, t)| (name, t.presence.and_then(|p| p.activity)));
        let chats = self
            .agents
            .iter()
            .filter(|(_, held)| held.live())
            .map(|(name, held)| (name, held.activity()));
        for (_, activity) in terminals
            .chain(chats)
            .filter(|(name, _)| name.0 == list && name.1 != but)
        {
            counts.open += 1;
            counts.working += usize::from(activity == Some(Activity::Working));
        }
        counts
    }

    /// Whether `from` spawned the terminal of `name` and its agent is yet to leave.
    pub(super) fn spawned_by(&self, name: &Name, from: u64) -> bool {
        self.spawned
            .iter()
            .any(|s| s.list == name.0 && s.tab == Some(name.1) && s.spawner == from && !s.left)
    }

    /// Keeps `text` for the agent of `name` and submits it as soon as it can take it.
    pub(super) fn hold(&mut self, name: Name, mut text: String) -> Result<agents::Told, Refusal> {
        // It is written to the agent that is there now.
        self.probe(&name);
        let (terminal, instance) = self
            .terminals
            .get(&name)
            .filter(|t| t.state == TabState::Live)
            .and_then(|t| Some((t, t.instance?)))
            .ok_or(Refusal::NoAgent)?;
        // Without it each line break is Enter.
        if !terminal.emulator.bracketed_paste() {
            return Err(Refusal::NotReady);
        }
        // An Enter right after it would only break the line.
        if text.ends_with('\\') {
            text.push(' ');
        }
        let serial = terminal.serial;
        self.messages.push(Message {
            to: name.clone(),
            serial,
            instance,
            text,
        });
        self.submit_messages();
        // Messages leave in order, so this one is still the last if it waits.
        let held = self.messages.last().is_some_and(|m| m.to == name);
        Ok(match held {
            true => agents::Told::Held,
            false => agents::Told::Submitted,
        })
    }

    /// Submits what waits for agents, each under the rule of the reports: see [`Self::submit`].
    /// What was for one that left or was closed is dropped, and its windows are told.
    pub(super) fn submit_messages(&mut self) {
        let terminals = &self.terminals;
        let mut dropped = Vec::new();
        self.messages.retain(|m| {
            let there = terminals.get(&m.to).is_some_and(|t| {
                t.serial == m.serial && t.state == TabState::Live && t.instance == Some(m.instance)
            });
            if !there {
                dropped.push(m.to.0.clone());
            }
            there
        });
        // The service ending closes everything, and its windows already know.
        if self.quitting {
            dropped.clear();
        }
        for list in dropped {
            let why = "A message waiting for an agent was not delivered: \
                       the agent left or its terminal was closed.";
            self.announce(&list, &Update::Failed(Fault::Service(why.into())));
        }
        let mut index = 0;
        while let Some(message) = self.messages.get(index) {
            let (to, text) = (message.to.clone(), message.text.clone());
            if !self.submit(&to, &text, Some(message.instance)) {
                index += 1;
                continue;
            }
            if let Some(terminal) = self.terminals.get_mut(&to) {
                terminal.typed_text(&text);
            }
            self.messages.remove(index);
        }
    }

    /// Submits `line` to an agent that can take it: only to the process of `only`, if given.
    pub(super) fn submit(&mut self, name: &Name, line: &str, only: Option<pty::Front>) -> bool {
        if !self.idle(name) {
            return false;
        }
        // What the last look saw may be over.
        self.probe(name);
        if !self.idle(name) {
            return false;
        }
        let Some(terminal) = self.terminals.get_mut(name) else {
            return false;
        };
        if only.is_some_and(|only| terminal.instance != Some(only)) {
            return false;
        }
        let mut bytes = encode_paste(line, true);
        bytes.push(b'\r');
        if terminal.input.try_send(bytes).is_err() {
            return false;
        }
        // Until the agent shows it or its turn starts, another line would land on this one.
        terminal.draft = Some(Draft::Submitted);
        terminal.typed = Instant::now();
        if terminal.emulator.follow_input() {
            self.redraw(name);
        }
        true
    }

    /// Whether a line can be submitted to the agent of a terminal.
    pub(super) fn idle(&self, name: &Name) -> bool {
        if let Some(held) = self.agents.get(name) {
            return held.ready();
        }
        self.terminals.get(name).is_some_and(|t| {
            t.state == TabState::Live
                && matches!(
                    t.presence.and_then(|p| p.activity),
                    Some(Activity::Done | Activity::Error)
                )
                && t.emulator.bracketed_paste()
                && t.prompt_free(self.quiet)
        })
    }

    /// The reports for `from`, taken, and its workers. One that is gone is told once.
    pub(super) fn news(&mut self, list: &str, from: u64) -> agents::News {
        let (mine, others): (Vec<_>, Vec<_>) = std::mem::take(&mut self.reports)
            .into_iter()
            .partition(|r| r.list == list && r.to == from);
        self.reports = others;
        let terminals = &self.terminals;
        let chats = &self.agents;
        let mut workers = Vec::new();
        let mut closable = 0;
        self.spawned.retain_mut(|spawned| {
            if spawned.list != list || spawned.spawner != from {
                return true;
            }
            spawned.give_up(Instant::now());
            let state = spawned.state(terminals, chats);
            let gone = state == WorkerState::Gone;
            // One that is gone is listed once, so it is always news.
            if !(gone && spawned.ended) {
                let fresh = std::mem::take(&mut spawned.unheard) || gone;
                workers.push(Worker {
                    folder: spawned.folder.clone(),
                    tab: spawned.tab,
                    state,
                    fresh,
                    since: spawned.tab.map_or(Duration::ZERO, |tab| {
                        let name = (spawned.list.clone(), tab);
                        let terminal = terminals.get(&name).map(|t| t.since);
                        let since = terminal.or_else(|| chats.get(&name).map(|held| held.since));
                        since.map_or(Duration::ZERO, |since| since.elapsed())
                    }),
                });
            }
            spawned.ended = gone;
            closable += usize::from(spawned.finished(terminals, chats));
            !gone || spawned.listed(terminals, chats)
        });
        let overdue = self.overdue_news(list, from);
        let mut reports = Vec::new();
        let mut silent = Vec::new();
        for report in mine {
            match report.text {
                Some(text) => reports.push((report.folder, text)),
                None => silent.push(report.folder),
            }
        }
        agents::News {
            overdue,
            reports,
            silent,
            workers,
            // Nothing is offered that would be refused.
            closable: if allowed(AiFeature::Close) {
                closable
            } else {
                0
            },
        }
    }

    /// How the workers of `from` are and what they run. Unlike [`Self::news`], it takes
    /// nothing: asking twice answers the same.
    pub(super) fn status(
        &mut self,
        list: &str,
        from: u64,
        folder: Option<&Path>,
    ) -> Result<Vec<WorkerStatus>, agents::Refused> {
        if self.sender(&(list.to_owned(), from)).is_none() {
            return Err(agents::Refused::UnknownSender);
        }
        let now = Instant::now();
        self.spawned.iter_mut().for_each(|s| s.give_up(now));
        let terminals = &self.terminals;
        let chats = &self.agents;
        let table = pty::Table::default();
        let workers: Vec<WorkerStatus> = self
            .spawned
            .iter()
            .filter(|s| s.list == list && s.spawner == from)
            .filter(|s| folder.is_none_or(|folder| same_folder(&s.folder, folder)))
            .map(|spawned| {
                let state = spawned.state(terminals, chats);
                let chat = spawned
                    .tab
                    .and_then(|tab| chats.get(&(spawned.list.clone(), tab)))
                    .filter(|held| held.live());
                let terminal = spawned
                    .tab
                    .and_then(|tab| terminals.get(&(spawned.list.clone(), tab)))
                    .filter(|t| t.state == TabState::Live);
                WorkerStatus {
                    folder: spawned.folder.clone(),
                    tab: spawned.tab,
                    state,
                    since: terminal
                        .filter(|t| t.presence.is_some())
                        .map(|t| t.since)
                        .or_else(|| chat.map(|held| held.since))
                        .map(|since| since.elapsed()),
                    quiet: terminal.map(|t| t.printed.elapsed()),
                    // What an integrated agent runs cannot be seen from here.
                    commands: match chat {
                        Some(_) => Commands::Unavailable,
                        None => terminal.map_or(Commands::NoAgent, |t| t.commands(&table)),
                    },
                }
            })
            .collect();
        if folder.is_some() && workers.is_empty() {
            return Err(agents::Refused::NotWorker);
        }
        Ok(workers)
    }

    /// Closes the workers of `from`: the one in `folder`, which need not have reported, or
    /// every finished one. Their reports stay for [`Self::news`].
    pub(super) fn close_workers(
        &mut self,
        list: &str,
        from: u64,
        folder: Option<&Path>,
    ) -> Result<agents::Closed, agents::Refused> {
        if !allowed(AiFeature::Close) {
            return Err(agents::Refused::CloseOff);
        }
        if self.sender(&(list.to_owned(), from)).is_none() {
            return Err(agents::Refused::UnknownSender);
        }
        let now = Instant::now();
        self.spawned.iter_mut().for_each(|s| s.give_up(now));
        let terminals = &self.terminals;
        let chats = &self.agents;
        let mine = |s: &Spawned| s.list == list && s.spawner == from;
        let closing: Vec<PathBuf> = match folder {
            None => self
                .spawned
                .iter()
                .filter(|s| mine(s) && s.finished(terminals, chats))
                .map(|s| s.folder.clone())
                .collect(),
            Some(folder) => {
                let worker = self
                    .spawned
                    .iter()
                    .find(|s| mine(s) && same_folder(&s.folder, folder))
                    .ok_or(agents::Refused::NotWorker)?;
                match worker.state(terminals, chats) {
                    WorkerState::Starting => return Err(agents::Refused::Starting),
                    WorkerState::Running(Some(Activity::Working)) => {
                        return Err(agents::Refused::Working);
                    }
                    WorkerState::Running(Some(Activity::AwaitingReply)) => {
                        return Err(agents::Refused::Awaiting);
                    }
                    WorkerState::Gone if !worker.listed(terminals, chats) => {
                        return Err(agents::Refused::NotWorker);
                    }
                    _ => vec![worker.folder.clone()],
                }
            }
        };
        for folder in &closing {
            let at = self
                .spawned
                .iter()
                .position(|s| mine(s) && s.folder == *folder);
            let Some(tab) = at.and_then(|at| self.spawned.remove(at).tab) else {
                continue;
            };
            let name = (list.to_owned(), tab);
            self.close_agent(&name);
            self.close(&name);
            remembered::forget_worker(&name);
            self.dismissed.push(name);
            self.announce(list, &Update::Dismiss(tab));
        }
        let closed = |r: &Report| r.list == list && r.to == from && closing.contains(&r.folder);
        // That one it closed ended without a report is nothing left to tell.
        self.reports.retain(|r| r.text.is_some() || !closed(r));
        let unread = self.reports.iter().filter(|r| closed(r)).count();
        Ok(agents::Closed {
            folders: closing,
            unread,
        })
    }
}

impl Service {
    /// Who judges a command that `list`'s terminal `tab` asked for: whoever spawned it, or
    /// itself.
    pub(super) fn judge(&self, list: &str, tab: u64) -> Name {
        let spawned = |s: &&Spawned| s.list == list && s.tab == Some(tab);
        let tab = self.spawned.iter().find(spawned).map_or(tab, |s| s.spawner);
        (list.to_owned(), tab)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spawned_worker_starts_with_the_agent_of_its_creator() {
        let file = Path::new("/w/task.md");
        for (agent, start) in [
            (Agent::ClaudeCode, "claude \""),
            (Agent::Codex, "codex \""),
            (Agent::Pi, "pi \""),
            (Agent::OpenCode, "opencode --prompt \""),
            (Agent::Antigravity, "claude \""),
        ] {
            let line = line(agent, file).unwrap();
            assert!(line.starts_with(start), "{agent:?}: {line}");
        }
    }

    #[test]
    fn a_command_nobody_started_in_time_is_forgotten() {
        let asked = Instant::now();
        let mut spawned = Spawned {
            list: "l".into(),
            spawner: 1,
            folder: "/w".into(),
            line: Some("claude".into()),
            chat: None,
            asked,
            reported: false,
            tab: None,
            unheard: false,
            left: false,
            delivered: false,
            noticed: false,
            failed: false,
            ended: false,
        };
        spawned.give_up(asked + START_WITHIN);
        assert!(spawned.line.is_some());
        spawned.give_up(asked + START_WITHIN + Duration::from_secs(1));
        assert!(spawned.line.is_none());
    }
}
