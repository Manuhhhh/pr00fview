//! The command queue: the declarations, the processes of the approved ones and the warning of
//! one that takes too long. Nothing here ends a command on its own.
use super::{
    super::{
        agents::{self, Ask, Refused},
        pty,
    },
    Name, Service,
    orchestration::allowed,
    remembered,
};
use crate::{
    command_store, platform, repository_place,
    terminal::{endpoint, wire::encode_entries},
};
use pr00fview_core::{
    domain::{
        agent::AiFeature,
        commands::{Asker, Declaration, Grant, Kind, Limit, Outcome, Queue, Rejected},
    },
    ports::terminal::{CommandAction, CommandEntry, Fault, Progress, Update},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap},
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// How often a running command is looked at.
pub(super) const LOOK: Duration = Duration::from_millis(100);
/// How often the windows hear how long it has run.
const TELL_EVERY: Duration = Duration::from_secs(1);

struct Running {
    leader: platform::Leader,
    started: Instant,
    /// Somebody asked to end it.
    stopped: bool,
}

/// A command that passed its limit, for who judges it.
struct Warning {
    id: u64,
    to: Name,
    /// The line was submitted to its prompt.
    typed: bool,
    /// Its `wait` was told.
    heard: bool,
}

pub(super) struct Commands {
    queue: Queue,
    /// The tabs that declared or ran each command while this service runs.
    used: HashMap<u64, BTreeSet<Name>>,
    processes: HashMap<u64, Running>,
    limit: Limit,
    warnings: Vec<Warning>,
    /// Why what was stored could not be read: it is then not written over.
    unreadable: Option<String>,
    told: Instant,
}

impl Commands {
    /// Nothing declared and nothing read from disk.
    #[cfg(all(test, unix))]
    pub(super) fn empty() -> Self {
        Self {
            queue: queue(Vec::new(), None),
            used: HashMap::new(),
            processes: HashMap::new(),
            limit: Limit::default(),
            warnings: Vec::new(),
            unreadable: None,
            told: Instant::now(),
        }
    }

    pub(super) fn load() -> Self {
        let ((stored, grants), unreadable) = match command_store::load() {
            Ok(stored) => (stored, None),
            Err(e) => ((Vec::new(), None), Some(e)),
        };
        // A damaged file was set aside, so writing a new one loses nothing.
        let unreadable = unreadable
            .filter(|e| e.kind() != io::ErrorKind::InvalidData)
            .map(|e| format!("cannot read the declared commands: {e}"));
        let mut queue = queue(stored, grants);
        // What a folder removed meanwhile declared; the next save drops it from the store.
        queue.forget_gone(|folder| matches!(folder.try_exists(), Ok(false)));
        Self {
            queue: queue.with_once_seed(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_micros() as u64,
            ),
            used: HashMap::new(),
            processes: HashMap::new(),
            limit: command_store::limit(),
            warnings: Vec::new(),
            unreadable,
            told: Instant::now(),
        }
    }

    pub(super) fn running(&self) -> bool {
        !self.processes.is_empty()
    }

    /// The folders in use by a command.
    pub(super) fn folders(&self) -> impl Iterator<Item = std::path::PathBuf> {
        self.queue.busy_folders().map(Path::to_path_buf)
    }

    /// The command `id` as it is queued or running, or else as it is declared.
    fn entry(&self, id: u64) -> Option<CommandEntry> {
        let replaced = self.queue.replaced(id);
        let mut declaration = replaced
            .or_else(|| self.queue.declaration(id))
            .or_else(|| self.queue.completed_once(id))?
            .clone();
        // Keep the completed arguments paired with their outcome on disk, even
        // if another command causes a save while this one waits or runs.
        if let Some(run) = self.queue.run(id) {
            declaration.args.clone_from(&run.args);
        }
        let process = self.processes.get(&id);
        let run = self.queue.run(id).map(|run| Progress {
            running: run.running,
            elapsed: process.map_or(Duration::ZERO, |p| p.started.elapsed()),
            cpu: process.and_then(|p| pty::cpu_time(p.leader.id())),
            overdue: run.overdue,
        });
        let printed = declaration.last.is_some() || process.is_some();
        let log = printed.then(|| command_store::log_file(id).ok()).flatten();
        Some(CommandEntry {
            declaration,
            run,
            log,
            tabs: None,
        })
    }

    /// One entry per command; two while a run of a replaced line goes on: that one, then the
    /// line that waits for approval.
    fn listed(&self) -> Vec<CommandEntry> {
        let mut entries = Vec::new();
        for declared in self.queue.declarations() {
            entries.extend(self.entry(declared.id));
            if self.queue.replaced(declared.id).is_some() {
                entries.push(CommandEntry {
                    declaration: declared.clone(),
                    run: None,
                    log: None,
                    tabs: None,
                });
            }
        }
        entries
    }

    /// What `folder` can run by a yes given elsewhere in its repository. Looking declares
    /// nothing: `command run` does, through [`Queue::cover`].
    fn inherited(&self, folder: &Path) -> impl Iterator<Item = CommandEntry> {
        let place = repository_place::place(folder);
        let found = place.map(|place| self.queue.inherited(folder, &place));
        found
            .unwrap_or_default()
            .into_iter()
            .map(|declaration| CommandEntry {
                declaration,
                run: None,
                log: None,
                tabs: None,
            })
    }

    fn entries(&self) -> Vec<CommandEntry> {
        let mut entries = self.listed();
        entries.extend(
            self.queue
                .one_offs()
                .iter()
                .filter_map(|d| self.entry(d.id)),
        );
        entries
    }

    /// The entries as the windows of `list` hear them, each with its tabs that used it.
    fn entries_for(&self, list: &str) -> Vec<CommandEntry> {
        let mut entries = self.entries();
        for entry in &mut entries {
            let used = self.used.get(&entry.declaration.id).into_iter().flatten();
            let mine = used.filter(|name| name.0 == list).map(|name| name.1);
            entry.tabs = Some(mine.collect());
        }
        entries
    }
}

/// The queue as stored. A list from before there were grants makes one of each approval it
/// holds, so what was approved covers the other worktrees too.
fn queue(stored: Vec<Declaration>, grants: Option<Vec<Grant>>) -> Queue {
    let migrate = grants.is_none();
    let mut queue = Queue::stored(stored).with_grants(grants.unwrap_or_default());
    if migrate {
        for (id, folder) in folders(&queue) {
            if let Some(place) = repository_place::place(&folder) {
                queue.grant(id, &place);
            }
        }
    }
    queue
}

fn folders(queue: &Queue) -> Vec<(u64, PathBuf)> {
    let all = queue.declarations().iter();
    all.map(|d| (d.id, d.folder.clone())).collect()
}

fn shell_command(env: &endpoint::Env, line: &str) -> Command {
    #[cfg(unix)]
    {
        let shell = env
            .get(std::ffi::OsStr::new("SHELL"))
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| "/bin/sh".into());
        let mut command = Command::new(shell);
        command.arg("-c").arg(line);
        command
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Absolute: the folder of a project is searched for a bare name.
        let shell = env
            .get(std::ffi::OsStr::new("ComSpec"))
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| r"C:\Windows\System32\cmd.exe".into());
        let mut command = Command::new(shell);
        command.raw_arg(format!("/d /s /c \"{line}\""));
        command
    }
}

fn spawn(
    env: &endpoint::Env,
    declared: &Declaration,
    args: &[String],
    log: std::fs::File,
) -> io::Result<platform::Leader> {
    let mut command = if declared.allow_args {
        let mut words = declared.command.split_whitespace();
        let program = words.next().ok_or(io::ErrorKind::InvalidInput)?;
        // Windows routes batch files through cmd.exe, which interprets arguments.
        #[cfg(windows)]
        if matches!(Path::new(program).extension().and_then(|s| s.to_str()),
            Some(ext) if ext.eq_ignore_ascii_case("bat") || ext.eq_ignore_ascii_case("cmd"))
        {
            return Err(io::Error::other("arguments require a native executable"));
        }
        let mut command = Command::new(program);
        command.args(words).args(args);
        command
    } else {
        shell_command(env, &declared.command)
    };
    command
        .current_dir(&declared.folder)
        .env_clear()
        .envs(endpoint::shell_env(env))
        .env_remove(agents::TERMINAL_VARIABLE)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log.try_clone()?))
        .stderr(Stdio::from(log));
    platform::spawn_group(&mut command)
}

fn reuse_hint(queue: &Queue, id: u64) -> String {
    let label = &queue.declaration(id).expect("existing Flint base").label;
    let label = if label
        .chars()
        .all(|c| c.is_alphanumeric() || "-_.".contains(c))
    {
        label.clone()
    } else {
        format!("'{}'", label.replace('\'', "'\\''"))
    };
    format!(
        "Flint command already declared. Use pr00fview --agents command run {label} --wait -- <args>"
    )
}

fn refused(why: Rejected) -> Refused {
    match why {
        Rejected::Invalid | Rejected::Reuse(_) => Refused::InvalidCommand,
        Rejected::Full => Refused::TooManyCommands,
        Rejected::Unknown => Refused::UnknownCommand,
        Rejected::Unapproved => Refused::NotApproved,
        Rejected::Busy => Refused::BusyCommand,
    }
}

/// `1h02m`, `4m10s` or `7s`.
fn span(duration: Duration) -> String {
    let seconds = duration.as_secs();
    let (hours, minutes, rest) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match (hours, minutes) {
        (0, 0) => format!("{rest}s"),
        (0, _) => format!("{minutes}m{rest:02}s"),
        _ => format!("{hours}h{minutes:02}m"),
    }
}

impl Service {
    pub(super) fn ask_commands(&mut self, list: &str, from: u64, ask: Ask) -> Value {
        let done = |refusal: Result<u64, Refused>| match refusal {
            Ok(id) => json!({"is": "command", "id": id}),
            Err(why) => agents::encode_refused("command", Err(why)),
        };
        if self.sender(&(list.to_owned(), from)).is_none() {
            return done(Err(Refused::UnknownSender));
        }
        // Housekeeping, also while declared commands are switched off.
        if let Ask::Forget(folder) = ask {
            return self.forget_commands(&folder);
        }
        if !allowed(AiFeature::Commands) {
            return done(Err(Refused::CommandsOff));
        }
        match ask {
            Ask::Once { folder, command } => {
                let Some(folder) = platform::real_path(&folder).ok().filter(|f| f.is_dir()) else {
                    return done(Err(Refused::InvalidCommand));
                };
                let by = Asker {
                    list: list.to_owned(),
                    tab: from,
                };
                let result = self.commands.queue.request_once(&folder, &command, by);
                if let Ok(id) = result {
                    self.used_by(id, (list.to_owned(), from));
                    self.start_commands();
                    self.announce_commands();
                }
                done(result.map_err(refused))
            }
            Ask::OnceStatus(id) => {
                let entry = self.commands.entry(id).filter(|e| e.declaration.is_once());
                encode_entries("command", entry.as_slice(), self.commands.limit)
            }
            Ask::Declare {
                folder,
                label,
                command,
                overrides,
                kind,
                allow_args,
            } => {
                // One way to write each folder: an approval is of that folder, not of a
                // link that may point elsewhere later.
                let Some(folder) = platform::real_path(&folder).ok().filter(|f| f.is_dir()) else {
                    return done(Err(Refused::InvalidCommand));
                };
                let queue = &mut self.commands.queue;
                queue.make_room(|folder| !folder.exists());
                let declared =
                    queue.declare_mode(&folder, &label, &command, overrides, kind, allow_args);
                if let Err(Rejected::Reuse(id)) = declared {
                    let mut answer = done(Err(Refused::InvalidCommand));
                    answer["reuse"] = json!(reuse_hint(queue, id));
                    return answer;
                }
                if let Ok(id) = declared {
                    self.used_by(id, (list.to_owned(), from));
                    let queue = &mut self.commands.queue;
                    if let Some(place) = repository_place::place(&folder) {
                        queue.cover(&folder, &label, &place);
                    }
                    self.save_commands();
                }
                done(declared.map_err(refused))
            }
            Ask::Run {
                folder,
                label,
                args,
                supports_args,
            } => {
                let by = Asker {
                    list: list.to_owned(),
                    tab: from,
                };
                let folder = platform::known_path(&folder);
                self.cover(&folder, &label);
                if !supports_args
                    && self
                        .commands
                        .queue
                        .named(&folder, &label)
                        .is_some_and(|d| d.allow_args)
                {
                    return done(Err(Refused::InvalidCommand));
                }
                let queued = self.enqueue(&folder, &label, Some(by), None, args);
                if let Ok(id) = queued {
                    self.used_by(id, (list.to_owned(), from));
                    self.announce_commands();
                }
                done(queued.map_err(refused))
            }
            Ask::Stop(id) => {
                let me = (list.to_owned(), from);
                let by = self.commands.queue.run(id).and_then(|run| run.by.clone());
                let mine = by.is_some_and(|by| {
                    (by.list == me.0 && by.tab == me.1) || self.judge(&by.list, by.tab) == me
                });
                if !mine {
                    return done(Err(Refused::NotYourCommand));
                }
                self.stop_command(id);
                done(Ok(id))
            }
            Ask::List(folder) => {
                let mut entries = self.commands.listed();
                if let Some(folder) = folder {
                    entries.extend(self.commands.inherited(&platform::known_path(&folder)));
                }
                encode_entries("command", &entries, self.commands.limit)
            }
            Ask::Forget(_) => unreachable!("answered above"),
        }
    }

    /// Prunes what was declared in a folder that was removed. One that is still there keeps
    /// everything: any program of a terminal can ask this.
    fn forget_commands(&mut self, folder: &Path) -> Value {
        let (mut forgotten, mut kept) = (Vec::new(), 0);
        if matches!(folder.try_exists(), Ok(false)) {
            (forgotten, kept) = self.commands.queue.forget_under(folder);
        }
        for id in &forgotten {
            self.commands.used.remove(id);
        }
        if !forgotten.is_empty() {
            self.save_commands();
        }
        json!({"is": "command", "forgotten": forgotten.len(), "kept": kept})
    }

    /// What the user did in a window.
    pub(super) fn command_action(
        &mut self,
        action: CommandAction,
        legacy: bool,
        supports_args: bool,
        // The tab on screen in that window: what it runs from here is used there.
        shown: Option<Name>,
    ) {
        let allow_args = matches!(
            action,
            CommandAction::ApproveWithArgs { .. } | CommandAction::AddWithArgs { .. }
        );
        match action {
            CommandAction::ApproveOnce {
                id,
                folder,
                command,
            } => {
                if allowed(AiFeature::Commands)
                    && self.commands.queue.approve_once(id, &folder, &command)
                {
                    self.start_commands();
                }
                self.announce_commands();
            }
            CommandAction::ApproveWithArgs {
                folder,
                label,
                command,
                overrides,
                kind,
            }
            | CommandAction::Approve {
                folder,
                label,
                command,
                overrides,
                kind,
            } => {
                let queue = &mut self.commands.queue;
                // A window from before categories could only show the line and overrides.
                // Recover just the missing category and still check everything it showed.
                let kind = if legacy {
                    queue
                        .declarations()
                        .iter()
                        .find(|d| d.folder == folder && d.label == label)
                        .map_or(kind, |d| d.kind)
                } else {
                    kind
                };
                if allowed(AiFeature::Commands)
                    && queue.approve_mode(&folder, &label, &command, overrides, kind, allow_args)
                {
                    self.grant(&folder, &label);
                    self.save_commands();
                } else {
                    self.announce_commands();
                }
            }
            CommandAction::AddWithArgs {
                folder,
                label,
                command,
                kind,
            }
            | CommandAction::Add {
                folder,
                label,
                command,
                kind,
            } => {
                if let (Some(id), Some(shown)) = (
                    self.add_command(&folder, &label, &command, kind, allow_args),
                    shown,
                ) {
                    self.used_by(id, shown);
                    self.announce_commands();
                }
            }
            CommandAction::RunWithArgs {
                folder,
                label,
                command,
                args,
            } => {
                if allowed(AiFeature::Commands) {
                    match self.enqueue(&folder, &label, None, Some(&command), args) {
                        Ok(id) => shown.into_iter().for_each(|tab| self.used_by(id, tab)),
                        Err(_) => self.commands_failed(
                            "Cannot run with these arguments. Check the command and its approval."
                                .into(),
                        ),
                    }
                }
                self.announce_commands();
            }
            CommandAction::Run { folder, label } => {
                let reusable = self
                    .commands
                    .queue
                    .named(&folder, &label)
                    .is_some_and(|d| d.allow_args);
                if allowed(AiFeature::Commands) && (supports_args || !reusable) {
                    // Refused only when what was shown is over: the list says how it is.
                    let queued = self.enqueue(&folder, &label, None, None, Vec::new());
                    if let (Ok(id), Some(shown)) = (queued, shown) {
                        self.used_by(id, shown);
                    }
                }
                self.announce_commands();
            }
            CommandAction::Stop(id) => self.stop_command(id),
            CommandAction::Remove(id) => self.remove_command(id),
            CommandAction::Yolo(on) => self.choose_yolo(on),
            CommandAction::AcceptEdits(on) => self.choose_edits(on),
            CommandAction::Limit(limit) => {
                let limit = Limit::from_stored(&limit.stored());
                match command_store::save_limit(limit) {
                    Ok(()) => self.commands.limit = limit,
                    Err(e) => self.commands_failed(format!("cannot save the limit: {e}")),
                }
                self.announce_commands();
            }
        }
    }

    /// What the user wrote in a window, approved for the repository like any other yes.
    fn add_command(
        &mut self,
        folder: &Path,
        label: &str,
        command: &str,
        kind: Kind,
        allow_args: bool,
    ) -> Option<u64> {
        if !allowed(AiFeature::Commands) {
            self.announce_commands();
            return None;
        }
        // Written as the declarations of programs are: see `ask_commands`.
        let Ok(folder) = platform::real_path(folder) else {
            self.commands_failed("the folder of the command cannot be read".into());
            return None;
        };
        let queue = &mut self.commands.queue;
        queue.make_room(|folder| !folder.exists());
        match queue.declare_mode(&folder, label, command, false, kind, allow_args) {
            Ok(id) => {
                queue.approve_mode(&folder, label, command, false, kind, allow_args);
                self.grant(&folder, label);
                self.save_commands();
                return Some(id);
            }
            Err(Rejected::Reuse(id)) => {
                let hint = reuse_hint(queue, id);
                self.commands_failed(hint);
            }
            Err(Rejected::Full) => self.commands_failed("no more commands can be added".into()),
            Err(_) => self.commands_failed(
                "a command needs a short name and one line of visible text".into(),
            ),
        }
        None
    }

    fn used_by(&mut self, id: u64, tab: Name) {
        self.commands.used.entry(id).or_default().insert(tab);
    }

    /// Takes along what the repository of `folder` was granted for `label`.
    fn cover(&mut self, folder: &Path, label: &str) {
        let Some(place) = repository_place::place(folder) else {
            return;
        };
        let queue = &mut self.commands.queue;
        queue.make_room(|folder| !folder.exists());
        if queue.cover(folder, label, &place) {
            self.save_commands();
        }
    }

    /// Makes the yes just given in `folder` one for its repository, also for what is already
    /// declared in other worktrees.
    fn grant(&mut self, folder: &Path, label: &str) {
        let Some(place) = repository_place::place(folder) else {
            return;
        };
        let queue = &mut self.commands.queue;
        let found = queue.named(folder, label);
        let Some(id) = found.map(|d| d.id) else {
            return;
        };
        queue.grant(id, &place);
        for (_, other) in folders(queue) {
            if repository_place::place(&other).as_ref() == Some(&place) {
                queue.cover(&other, label, &place);
            }
        }
    }

    /// Forgets a declaration, and takes its yes back in every worktree of its repository.
    fn remove_command(&mut self, id: u64) {
        let queue = &mut self.commands.queue;
        let Some(gone) = queue.declaration(id).cloned() else {
            return;
        };
        if gone.is_once() {
            self.stop_command(id);
            return;
        }
        if !queue.remove(id) {
            return;
        }
        self.commands.used.remove(&id);
        if gone.approved {
            let (label, command) = (&gone.label, &gone.command);
            let place = repository_place::place(&gone.folder);
            queue.revoke_declaration(place.as_ref(), &gone);
            for (other, folder) in folders(queue) {
                let same = queue.declaration(other).is_some_and(|d| {
                    d.label == *label
                        && d.command == *command
                        && d.overrides == gone.overrides
                        && d.allow_args == gone.allow_args
                        && d.kind == gone.kind
                });
                // A folder that is gone cannot tell its repository, and may be made again.
                // Without the place of the removed one, any repository may be the one.
                let covered = repository_place::place(&folder).map_or_else(
                    || !folder.exists(),
                    |at| place.as_ref().is_none_or(|place| *place == at),
                );
                if same && covered {
                    queue.unapprove(other);
                }
            }
        }
        self.save_commands();
    }

    /// Allows everything or stops, unless declared commands are switched off.
    pub(super) fn choose_yolo(&mut self, on: bool) {
        let on = on && allowed(AiFeature::Commands);
        remembered::choose_yolo(on);
        self.set_yolo(on);
    }

    /// Whether integrated agents edit files without asking; yolo covers it while on.
    pub(super) fn choose_edits(&mut self, on: bool) {
        remembered::choose_edits(on);
        self.set_edits(on);
    }

    /// The chosen level comes back with a window, unless declared commands are off.
    pub(super) fn restore_permissions(&mut self) {
        if !allowed(AiFeature::Commands) {
            return;
        }
        if remembered::edits() {
            self.set_edits(true);
        }
        if remembered::yolo() {
            self.set_yolo(true);
        }
    }

    fn set_edits(&mut self, on: bool) {
        if self.accept_edits == on {
            return;
        }
        self.accept_edits = on;
        self.follow_permissions();
        for id in self.windows() {
            self.send(id, &Update::AcceptEdits(on));
        }
    }

    fn set_yolo(&mut self, on: bool) {
        self.commands.queue.set_yolo(on);
        // The integrated agents show it as their mode.
        self.follow_permissions();
        // Allowing everything covers what the integrated agents already wait for.
        if on {
            self.grant_agents();
            self.start_commands();
        }
        for id in self.windows() {
            self.send(id, &Update::Yolo(on));
        }
        self.announce_commands();
    }

    /// Everything is allowed: the footer's "Allow all".
    pub(super) fn allows_all(&self) -> bool {
        self.commands.queue.yolo()
    }

    /// Yolo is on only while there is a window that shows it. The choice stays stored.
    pub(super) fn end_unseen_yolo(&mut self) {
        if !self.windows().is_empty() {
            return;
        }
        if self.commands.queue.yolo() {
            self.set_yolo(false);
        }
        self.set_edits(false);
    }

    fn enqueue(
        &mut self,
        folder: &Path,
        label: &str,
        by: Option<Asker>,
        expected_base: Option<&str>,
        args: Vec<String>,
    ) -> Result<u64, Rejected> {
        let id = self
            .commands
            .queue
            .request_args(folder, label, by, expected_base, args)?;
        self.start_commands();
        self.announce_commands();
        Ok(id)
    }

    /// Stops what runs and drops what waits.
    pub(super) fn stop_commands(&mut self) {
        let ids: Vec<u64> = self
            .commands
            .entries()
            .iter()
            .map(|e| e.declaration.id)
            .collect();
        for id in ids {
            self.stop_command(id);
        }
    }

    fn stop_command(&mut self, id: u64) {
        if self.commands.queue.cancel(id)
            && let Some(process) = self.commands.processes.get_mut(&id)
        {
            process.stopped = true;
            platform::kill_group(&process.leader);
        }
        self.announce_commands();
    }

    /// Starts whatever its turn has come to.
    fn start_commands(&mut self) {
        loop {
            let started = self.commands.queue.start();
            if started.is_empty() {
                return;
            }
            for id in started {
                if let Err(e) = self.start_command(id) {
                    let failed = Outcome::Failed(None, Duration::ZERO);
                    self.commands.queue.finish(id, failed);
                    self.commands_failed(format!("cannot run command {id}: {e}"));
                }
            }
        }
    }

    fn start_command(&mut self, id: u64) -> io::Result<()> {
        // Turned off while it waited.
        if !allowed(AiFeature::Commands) {
            return Err(io::Error::other("declared commands are turned off"));
        }
        let declared = self
            .commands
            .queue
            .declaration(id)
            .ok_or(io::ErrorKind::NotFound)?;
        let path = command_store::log_file(id)?;
        let mut log = command_store::new_log(&path)?;
        let started = spawn(
            &self.env,
            declared,
            &self
                .commands
                .queue
                .run(id)
                .ok_or(io::ErrorKind::NotFound)?
                .args,
            log.try_clone()?,
        );
        let leader = started.inspect_err(|e| {
            let _ = writeln!(log, "pr00fview: cannot start: {e}");
        })?;
        self.commands.processes.insert(
            id,
            Running {
                leader,
                started: Instant::now(),
                stopped: false,
            },
        );
        Ok(())
    }

    /// Ends what finished, and warns about what takes too long.
    pub(super) fn watch_commands(&mut self) {
        for &id in self.commands.processes.keys() {
            // One that cannot be looked at now is looked at again.
            let _ = command_store::log_file(id).and_then(|log| command_store::trim_log(&log));
        }
        let mut ended = Vec::new();
        let mut late = Vec::new();
        let commands = &mut self.commands;
        for (&id, process) in &mut commands.processes {
            let elapsed = process.started.elapsed();
            let outcome = match process.leader.try_wait() {
                Ok(None) => {
                    if commands.queue.overdue(id, elapsed, commands.limit) {
                        late.push(id);
                    }
                    continue;
                }
                _ if process.stopped => Outcome::Stopped(elapsed),
                Ok(Some(status)) if status.success() => Outcome::Passed(elapsed),
                Ok(Some(status)) => Outcome::Failed(status.code(), elapsed),
                Err(_) => Outcome::Failed(None, elapsed),
            };
            ended.push((id, outcome));
        }
        let changed = !ended.is_empty() || !late.is_empty();
        for &(id, outcome) in &ended {
            self.commands.processes.remove(&id);
            self.commands.warnings.retain(|w| w.id != id);
            self.commands.queue.finish(id, outcome);
        }
        for id in late {
            let by = self.commands.queue.run(id).and_then(|run| run.by.clone());
            // The user's own run has no orchestrator: the window warns.
            if let Some(by) = by {
                let to = self.judge(&by.list, by.tab);
                self.commands.warnings.push(Warning {
                    id,
                    to,
                    typed: false,
                    heard: false,
                });
            }
        }
        if !ended.is_empty() {
            self.start_commands();
            if ended
                .iter()
                .any(|(id, _)| self.commands.queue.declaration(*id).is_some())
            {
                self.save_commands();
            } else {
                self.announce_commands();
            }
        } else if changed || (self.commands.running() && self.commands.told.elapsed() >= TELL_EVERY)
        {
            self.announce_commands();
        }
        self.type_warnings();
    }

    /// Submits the warning to the prompt of who judges, once it can take it. It holds only
    /// numbers: the command is text a program wrote.
    fn type_warnings(&mut self) {
        for index in 0..self.commands.warnings.len() {
            let warning = &self.commands.warnings[index];
            if warning.typed || warning.heard || !allowed(AiFeature::Notify) {
                continue;
            }
            let (id, to) = (warning.id, warning.to.clone());
            // Asked first: what it used is read from the system only once it can be typed.
            if !self.idle(&to) {
                continue;
            }
            let Some(run) = self.commands.entry(id).and_then(|e| e.run) else {
                continue;
            };
            let queue = &self.commands.queue;
            let longest = queue
                .replaced(id)
                .or_else(|| queue.declaration(id))
                .and_then(|d| d.longest);
            let past = longest.map_or_else(
                || "the time given to a command that never passed".into(),
                |took| format!("its longest passing run of {}", span(took)),
            );
            let cpu = run.cpu.map_or_else(|| "an unknown".into(), span);
            let line = format!(
                "[Pr00fview] Command {id} has run {}, past {past}, with {cpu} of processor time. It goes on. Run pr00fview --agents \
                 command list to judge it, and pr00fview --agents command stop {id} only if \
                 it is hung.",
                span(run.elapsed)
            );
            if self.submit(&to, &line, None) {
                self.commands.warnings[index].typed = true;
            }
        }
    }

    /// The commands `from` judges that passed their limit and it has not heard of.
    pub(super) fn overdue_news(&mut self, list: &str, from: u64) -> Vec<CommandEntry> {
        let mut fresh = Vec::new();
        for warning in &mut self.commands.warnings {
            if !warning.heard && warning.to.0 == list && warning.to.1 == from {
                warning.heard = true;
                fresh.push(warning.id);
            }
        }
        fresh
            .into_iter()
            .filter_map(|id| self.commands.entry(id))
            .collect()
    }

    fn save_commands(&mut self) {
        let saved = match &self.commands.unreadable {
            Some(why) => Err(why.clone()),
            None => command_store::save(
                self.commands.queue.declarations(),
                self.commands.queue.grants(),
            )
            .map_err(|e| format!("cannot save the declared commands: {e}")),
        };
        if let Err(why) = saved {
            self.commands_failed(why);
        }
        self.announce_commands();
    }

    fn windows(&self) -> Vec<u64> {
        let windows = self.clients.iter().filter(|(_, c)| c.window);
        windows.map(|(id, _)| *id).collect()
    }

    fn commands_failed(&mut self, why: String) {
        for id in self.windows() {
            self.send(id, &Update::Failed(Fault::Service(why.clone())));
        }
    }

    pub(super) fn send_commands(&mut self, client: u64) {
        self.send_entries(client);
        self.send(client, &Update::Yolo(self.commands.queue.yolo()));
        self.send(client, &Update::AcceptEdits(self.accept_edits));
        if let Some(why) = self.commands.unreadable.clone() {
            self.send(client, &Update::Failed(Fault::Service(why)));
        }
    }

    fn announce_commands(&mut self) {
        self.commands.told = Instant::now();
        for id in self.windows() {
            self.send_entries(id);
        }
    }

    fn send_entries(&mut self, client: u64) {
        let Some(list) = self.clients.get(&client).map(|c| &c.list) else {
            return;
        };
        let entries = self.commands.entries_for(list);
        self.send(client, &Update::Commands(entries, self.commands.limit));
    }
}
