//! Listing, messaging, waiting on and closing the other agents.
use super::{fail, farewell, listing, switched_off, worker_folder};
use pr00fview_core::{
    domain::agent::{Activity, AiFeature, possibly_stuck},
    ports::git::{GitRead, Status},
};
use std::{
    fmt::Write,
    io,
    path::Path,
    time::{Duration, Instant},
};
use verify_core::terminal::agents::{
    self, Agents, Commands, Error, News, Refused, Told, WorkerState, WorkerStatus,
};

/// Changed files listed for each agent.
pub(super) const MAX_FILES: usize = 30;

pub fn list() -> i32 {
    let env = std::env::vars_os().collect();
    match agents::list(&env) {
        Ok(found) => {
            let git = verify_core::navigation::Project;
            print!("{}", describe(&found, |folder| git.status(folder)));
            0
        }
        Err(e) => fail(&e),
    }
}

pub fn tell(to: u64, text: &str) -> i32 {
    let env = std::env::vars_os().collect();
    match agents::tell(&env, to, text) {
        Ok(told) => {
            match told {
                Told::Left => println!(
                    "Left in the prompt of terminal {to}: its agent reports no state. The user \
                     decides whether to send it; do not wait for an answer."
                ),
                Told::Submitted => println!("Submitted to the agent in terminal {to}."),
                Told::Held => println!(
                    "Held for terminal {to}: it is submitted by itself once that agent's turn \
                     is over and its prompt is empty. Do not send it again."
                ),
            }
            0
        }
        Err(e) => fail(&e),
    }
}

pub fn status(target: Option<&str>) -> i32 {
    let env = std::env::vars_os().collect();
    let folder = match target.map(worker_folder).transpose() {
        Ok(folder) => folder,
        Err(e) => return fail(&Error::Io(e)),
    };
    match agents::status(&env, folder.as_deref()) {
        Ok(workers) => {
            print!("{}", report_status(&workers));
            0
        }
        Err(e) => fail(&e),
    }
}

pub fn close(target: Option<&str>) -> i32 {
    let env = std::env::vars_os().collect();
    if let Some(off) = switched_off(AiFeature::Close, Refused::CloseOff) {
        return fail(&off);
    }
    let folder = match target.map(worker_folder).transpose() {
        Ok(folder) => folder,
        Err(e) => return fail(&Error::Io(e)),
    };
    match agents::close(&env, folder.as_deref()) {
        Ok(closed) => {
            print!("{}", farewell(&closed));
            0
        }
        Err(e) => fail(&e),
    }
}

/// How long one `wait` waits: agents end a command of theirs after two minutes.
pub(super) const PATIENCE: Duration = Duration::from_secs(100);

pub fn wait() -> i32 {
    let env = std::env::vars_os().collect();
    let until = Instant::now() + PATIENCE;
    loop {
        let news = match agents::news(&env) {
            Ok(news) => news,
            Err(e) => return fail(&e),
        };
        let fresh = !news.reports.is_empty()
            || !news.silent.is_empty()
            || !news.overdue.is_empty()
            || news.workers.iter().any(|w| w.fresh);
        if fresh || news.workers.is_empty() || Instant::now() >= until {
            print!("{}", tidings(&news));
            return 0;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

pub(super) fn tidings(news: &News) -> String {
    let mut out = String::new();
    for (folder, text) in &news.reports {
        out.push_str(&format!(
            "Report of the worker in {} (its claim, not proof: check it):\n{text}\n\n",
            folder.display()
        ));
    }
    for folder in &news.silent {
        out.push_str(&format!(
            "The worker in {} finished without a report: nothing says how it went.\n\n",
            folder.display()
        ));
    }
    if !news.overdue.is_empty() {
        out.push_str("Passed its limit and still running; nothing was stopped:\n");
        out.push_str(&listing(&news.overdue));
        for entry in &news.overdue {
            let id = entry.declaration.id;
            let _ = writeln!(
                out,
                "It may only be slow, such as rebuilding a cache. If it is hung: \
                 pr00fview --agents command stop {id}"
            );
        }
        out.push('\n');
    }
    if news.workers.is_empty() {
        out.push_str("No worker is open.\n");
    }
    for worker in &news.workers {
        let state = state_text(worker.state);
        out.push_str(&format!("- {}: {state}", worker.folder.display()));
        if worker.state == WorkerState::Running(Some(Activity::Working))
            && worker.since >= VERY_LONG
        {
            let _ = write!(
                out,
                " for {}; see what it runs with pr00fview --agents status",
                duration(worker.since)
            );
        }
        out.push('\n');
    }
    if news.closable > 0 {
        let _ = writeln!(
            out,
            "Workers that can be closed: {}. Run pr00fview --agents close once you have what \
             you need from them.",
            news.closable
        );
    }
    out
}

/// A turn this long is worth a look at what it runs.
pub(super) const VERY_LONG: Duration = Duration::from_secs(15 * 60);

pub(super) fn state_text(state: WorkerState) -> &'static str {
    match state {
        WorkerState::Starting => "starting",
        WorkerState::Gone => "its terminal ended",
        WorkerState::Left => "its agent left, its shell is still open",
        WorkerState::Running(Some(Activity::Working)) => "working",
        WorkerState::Running(Some(Activity::AwaitingReply)) => {
            "waiting for the user: ask them to answer in its terminal"
        }
        WorkerState::Running(Some(Activity::Done)) => "finished its turn",
        WorkerState::Running(Some(Activity::Error)) => "reports an error",
        WorkerState::Running(None) => "running, it says nothing",
    }
}

/// Whole seconds under a minute, else whole minutes, with hours from the first one.
pub(super) fn duration(time: Duration) -> String {
    let secs = time.as_secs();
    match (secs / 3600, secs / 60) {
        (0, 0) => format!("{secs} s"),
        (0, minutes) => format!("{minutes} min"),
        (hours, minutes) => format!("{hours} h {} min", minutes % 60),
    }
}

pub(super) fn report_status(workers: &[WorkerStatus]) -> String {
    if workers.is_empty() {
        return "No worker is open.\n".into();
    }
    let mut out = String::new();
    for worker in workers {
        let state = state_text(worker.state);
        let _ = write!(out, "- {}: {state}", worker.folder.display());
        // How long only says something of what the agent reports.
        if let (WorkerState::Running(Some(_)), Some(since)) = (worker.state, worker.since) {
            let _ = write!(out, " for {}", duration(since));
        }
        if let Some(quiet) = worker.quiet {
            let _ = write!(
                out,
                "; its terminal printed nothing for {}",
                duration(quiet)
            );
        }
        out.push('\n');
        if matches!(worker.state, WorkerState::Running(_)) {
            commands(&mut out, &worker.commands);
        }
    }
    out.push_str(
        "These are facts, not a verdict: a command may wait on purpose. Nothing was stopped.\n",
    );
    out
}

pub(super) fn commands(out: &mut String, commands: &Commands) {
    let (list, helpers, more) = match commands {
        Commands::Unavailable => {
            out.push_str("    the commands it runs cannot be read on this system\n");
            return;
        }
        Commands::NoAgent => {
            out.push_str("    no agent is in front of its terminal\n");
            return;
        }
        Commands::Running {
            list,
            helpers,
            more,
        } => (list, *helpers, *more),
    };
    if list.is_empty() && more == 0 {
        out.push_str("    no command is running below its agent\n");
    }
    for process in list {
        let _ = write!(
            out,
            "    {:indent$}{} (running {}, CPU {})",
            "",
            process.command,
            duration(process.elapsed),
            duration(process.cpu),
            indent = process.depth * 2,
        );
        if possibly_stuck(process.elapsed, process.cpu) {
            out.push_str(": possibly stuck, long with little CPU");
        }
        out.push('\n');
    }
    if more > 0 {
        let _ = writeln!(out, "    and {more} more processes, not listed");
    }
    if helpers > 0 {
        let _ = writeln!(
            out,
            "    not listed: {helpers} processes that started with the agent, such as MCP servers"
        );
    }
}

pub(super) fn describe(found: &Agents, status: impl Fn(&Path) -> io::Result<Status>) -> String {
    let mut out = format!("You are in terminal {}.\n", found.you);
    if found.others.is_empty() {
        out.push_str("No other agent is running.\n");
        return out;
    }
    out.push_str(
        "Changes are those of each agent's folder: Git does not tell who made them, and \
         agents in one folder share them.\n",
    );
    for peer in &found.others {
        let activity = match peer.presence.activity {
            Some(Activity::Working) => "working",
            Some(Activity::AwaitingReply) => "waiting for the user",
            Some(Activity::Done) => "done",
            Some(Activity::Error) => "error",
            None => "status not reported",
        };
        let name = peer.presence.agent.name();
        let _ = write!(out, "\nTerminal {}: {name}, {activity}\n", peer.tab);
        let Some(folder) = &peer.folder else {
            out.push_str("  folder unknown\n");
            continue;
        };
        let _ = writeln!(out, "  folder: {}", folder.display());
        match status(folder) {
            Ok(status) => files(&mut out, &status),
            Err(e) if e.kind() == io::ErrorKind::Unsupported => {
                out.push_str("  not a Git repository\n");
            }
            Err(e) => {
                let _ = writeln!(out, "  changes unknown: {e}");
            }
        }
    }
    out
}

pub(super) fn files(out: &mut String, status: &Status) {
    if let Some(branch) = &status.branch {
        let _ = writeln!(out, "  branch: {branch}");
    }
    // A partly staged file has two entries.
    let mut changed: Vec<_> = status.entries.iter().map(|e| (&e.path, e.status)).collect();
    changed.sort();
    changed.dedup_by_key(|c| c.0);
    if changed.is_empty() {
        out.push_str("  no uncommitted changes\n");
        return;
    }
    let _ = writeln!(out, "  uncommitted changes: {}", changed.len());
    for (path, letter) in changed.iter().take(MAX_FILES) {
        let _ = writeln!(out, "    {letter} {}", path.display());
    }
    if let Some(rest) = changed.len().checked_sub(MAX_FILES).filter(|n| *n > 0) {
        let _ = writeln!(out, "    and {rest} more");
    }
}
