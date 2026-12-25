//! `pr00fview --agents`: what an agent in a terminal learns about the others, how it
//! writes to them, and how it opens, hears and closes its workers. Its readers are programs, so it speaks English only.
use pr00fview_core::{
    domain::agent::{Activity, AiFeature},
    ports::{
        git::{GitRead, Status},
        worktree::{CreateError, Worktrees},
    },
};
use std::{
    fmt::Write,
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use verify_core::terminal::agents::{
    self, Agents, Closed, Error, News, Refusal, Refused, WorkerState,
};

/// Changed files listed for each agent.
const MAX_FILES: usize = 30;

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
        Ok(()) => {
            println!(
                "Left in the prompt of terminal {to}. The user decides whether to send it; \
                 do not wait for an answer."
            );
            0
        }
        Err(e) => fail(&e),
    }
}

/// The refusal of `feature` when the user turned it off, or why that cannot be known.
fn switched_off(feature: AiFeature, refused: Refused) -> Option<Error> {
    match agents::enabled(feature) {
        Ok(true) => None,
        Ok(false) => Some(Error::Spawn(refused)),
        Err(e) => Some(Error::Io(e)),
    }
}

/// What a worker is told besides its task.
fn brief(task: &str, branch: &str, instructions: Option<&str>) -> String {
    let mut brief = format!(
        "# Task on branch {branch}\n\n{task}\n\n## How to work\n\n\
         - You are in a worktree of your own on that branch. Commit your work there.\n\
         - Do not merge, push or touch other worktrees.\n\
         - When you are done, or if you cannot go on, run:\n  \
         `pr00fview --agents report \"<what you did, the commit, what you checked, what is left>\"`\n"
    );
    if let Some(instructions) = instructions {
        brief.push_str("\n## From the user, for every worker\n\n");
        brief.push_str(instructions);
        brief.push('\n');
    }
    brief
}

pub fn spawn(branch: &str, task: &str) -> i32 {
    let env = std::env::vars_os().collect();
    // Also refused by the service; asked here for one still running from an earlier version.
    if let Some(off) = switched_off(AiFeature::Spawn, Refused::SpawnOff) {
        return fail(&off);
    }
    // Not opened without what the user tells every worker.
    let instructions = match agents::instructions_to_send() {
        Ok(instructions) => instructions,
        Err(e) => {
            eprintln!("pr00fview: cannot read the instructions for workers: {e}");
            return 1;
        }
    };
    let brief = brief(task, branch, instructions.as_deref());
    let saved = match agents::save_task(&brief) {
        Ok(saved) => saved,
        Err(e) => return fail(&Error::Io(e)),
    };
    let code = open(&env, branch, &saved);
    if code != 0 {
        // No worker will read it.
        let _ = std::fs::remove_file(&saved);
    }
    code
}

/// Creates the worktree of `branch` and opens a worker in it on the task of `saved`.
fn open(env: &verify_core::terminal::Env, branch: &str, saved: &Path) -> i32 {
    // Asked first: nothing is created for a terminal that could not be opened.
    if let Err(e) = agents::ready(env, saved) {
        return fail(&e);
    }
    let git = verify_core::navigation::Project;
    let root = match std::env::current_dir() {
        Ok(root) => root,
        Err(e) => return fail(&Error::Io(e)),
    };
    let plan = match git.plan(&root, branch, None) {
        Ok(plan) => plan,
        Err(e) => return not_created(&e),
    };
    // Its hooks are programs of the repository: the window asks before running them.
    if let Err(e) = git.create(&root, &plan, false) {
        return not_created(&e);
    }
    let folder = plan.folder.display();
    match agents::spawn(env, &plan.folder, saved) {
        Ok(()) => {
            println!(
                "Opened a worker on branch {} in {folder}. Run pr00fview --agents wait to \
                 hear from it.",
                plan.branch
            );
            0
        }
        Err(e) => {
            eprintln!(
                "pr00fview: the worktree {folder} was created, with no worker in it. To try \
                 again, remove it first: {}",
                recovery(&plan.folder.to_string_lossy(), &plan.branch)
            );
            fail(&e)
        }
    }
}

/// How to remove the worktree of a worker that was not opened.
#[cfg(not(windows))]
fn recovery(folder: &str, branch: &str) -> String {
    use crate::shell::quoted;
    format!(
        "git worktree remove {} && git branch -d {}",
        quoted(folder),
        quoted(branch)
    )
}

/// How to remove the worktree of a worker that was not opened. Windows PowerShell has no
/// `&&`; running the second alone is harmless, as Git keeps a branch a worktree still holds.
#[cfg(windows)]
fn recovery(folder: &str, branch: &str) -> String {
    use crate::shell::quoted_windows;
    match (quoted_windows(folder), quoted_windows(branch)) {
        (Some(folder), Some(branch)) => {
            format!("\ngit worktree remove {folder}\ngit branch -d {branch}")
        }
        // Nothing to paste: a shell would read part of a name as a command.
        _ => "remove that worktree and its branch by hand, as their names are not safe to \
              paste in a shell"
            .into(),
    }
}

fn not_created(error: &CreateError) -> i32 {
    let why = match error {
        CreateError::BranchTaken(branch) => format!("the branch {branch} already exists"),
        CreateError::FolderTaken(folder) => format!("{} already exists", folder.display()),
        CreateError::NoStart => "there is no commit to start from".into(),
        CreateError::Git(why) => why.clone(),
        CreateError::Halfway { reason, .. } => format!("{reason}; part of it was left behind"),
    };
    eprintln!("pr00fview: {why}");
    1
}

pub fn report(text: &str) -> i32 {
    let env = std::env::vars_os().collect();
    match agents::report(&env, text) {
        Ok(()) => {
            println!("Reported.");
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

/// The folder of the worker named by `target`: that of the branch of that name in the
/// repository it is called from, else `target` as a folder.
fn worker_folder(target: &str) -> io::Result<PathBuf> {
    // Outside a repository there is no branch to look up.
    let worktrees = verify_core::navigation::Project
        .list(&std::env::current_dir()?)
        .unwrap_or_default();
    match worktrees
        .into_iter()
        .find(|w| w.branch.as_deref() == Some(target))
    {
        Some(worktree) => Ok(worktree.folder),
        None => std::path::absolute(target),
    }
}

fn farewell(closed: &Closed) -> String {
    if closed.folders.is_empty() {
        return "No worker to close: without a name, one is closed once it reported and its \
                turn is over, or once its terminal ended.\n"
            .into();
    }
    let mut out = String::new();
    for folder in &closed.folders {
        let _ = writeln!(out, "Closed the worker in {}.", folder.display());
    }
    out.push_str("Worktrees and branches are kept, with their commits.\n");
    if closed.unread > 0 {
        out.push_str("Unread reports are kept: run pr00fview --agents wait to read them.\n");
    }
    out
}

/// How long one `wait` waits: agents end a command of theirs after two minutes.
const PATIENCE: Duration = Duration::from_secs(100);

pub fn wait() -> i32 {
    let env = std::env::vars_os().collect();
    let until = Instant::now() + PATIENCE;
    loop {
        let news = match agents::news(&env) {
            Ok(news) => news,
            Err(e) => return fail(&e),
        };
        let fresh = !news.reports.is_empty() || news.workers.iter().any(|w| w.fresh);
        if fresh || news.workers.is_empty() || Instant::now() >= until {
            print!("{}", tidings(&news));
            return 0;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

fn tidings(news: &News) -> String {
    let mut out = String::new();
    for (folder, text) in &news.reports {
        out.push_str(&format!(
            "Report of the worker in {} (its claim, not proof: check it):\n{text}\n\n",
            folder.display()
        ));
    }
    if news.workers.is_empty() {
        out.push_str("No worker is open.\n");
    }
    for worker in &news.workers {
        let state = match worker.state {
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
        };
        out.push_str(&format!("- {}: {state}\n", worker.folder.display()));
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

fn fail(error: &Error) -> i32 {
    eprintln!("pr00fview: {}", explain(error));
    1
}

fn explain(error: &Error) -> String {
    match error {
        Error::Outside => {
            "this is not a Pr00fview terminal, or it was opened by an earlier version".into()
        }
        Error::Unsupported => {
            "the running terminal service is from another version; it is replaced once every \
             terminal and window is closed"
                .into()
        }
        Error::Io(e) => format!("cannot reach the terminal service: {e}"),
        Error::Spawn(why) => match why {
            Refused::NoWindow => "open a Pr00fview window: it lists the terminals",
            Refused::UnknownSender => "your terminal is no longer running",
            Refused::UnsafePath => "the path of the task cannot be typed in a shell",
            Refused::NotSpawned => "no agent spawned this terminal, so nobody awaits a report",
            Refused::TooLong => "the report is longer than 16 KiB",
            Refused::NotWorker => "no worker of yours is there",
            Refused::Working => "that worker is working; close it once its turn is over",
            Refused::Awaiting => {
                "that worker is waiting for the user: ask them to answer in its terminal"
            }
            Refused::Starting => "that worker is still starting; try again later",
            Refused::SpawnOff => {
                "the user turned off opening workers, in Pr00fview's Settings > AI"
            }
            Refused::CloseOff => {
                "the user turned off closing workers, in Pr00fview's Settings > AI"
            }
        }
        .into(),
        Error::Refused(why) => match why {
            Refusal::Yourself => "that is your own terminal",
            Refusal::TooLong => "the message is longer than 16 KiB",
            Refusal::UnknownSender => "your terminal is no longer running",
            Refusal::NoAgent => "no agent is running in that terminal",
            Refusal::AwaitingReply => "that agent is waiting for the user; try again later",
            Refusal::NotReady => "that agent cannot take a message now",
        }
        .into(),
    }
}

fn describe(found: &Agents, status: impl Fn(&Path) -> io::Result<Status>) -> String {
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

fn files(out: &mut String, status: &Status) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use pr00fview_core::{
        domain::agent::{Agent, Presence},
        ports::git::{Entry, Group},
    };
    use verify_core::terminal::agents::Peer;

    fn peer(tab: u64, folder: &str, activity: Option<Activity>) -> Peer {
        Peer {
            tab,
            presence: Presence {
                agent: Agent::Codex,
                activity,
            },
            folder: Some(folder.into()),
        }
    }

    #[test]
    fn each_agent_is_listed_with_its_state_and_the_changes_of_its_folder() {
        let entry = |group, path: &str, status| Entry {
            group,
            path: path.into(),
            old_path: None,
            status,
            lines: None,
        };
        let found = Agents {
            you: 1,
            others: vec![
                peer(2, "/w/api", Some(Activity::Working)),
                peer(3, "/tmp", None),
                peer(4, "/broken", Some(Activity::Done)),
            ],
        };
        let text = describe(&found, |folder| match folder.to_str() {
            Some("/w/api") => Ok(Status {
                branch: Some("develop".into()),
                entries: vec![
                    entry(Group::Staged, "b.rs", 'M'),
                    entry(Group::Unstaged, "b.rs", 'M'),
                    entry(Group::Untracked, "a.rs", '?'),
                ],
                ..Status::default()
            }),
            Some("/tmp") => Err(io::ErrorKind::Unsupported.into()),
            _ => Err(io::Error::other("no access")),
        });
        assert_eq!(
            text,
            "You are in terminal 1.\n\
             Changes are those of each agent's folder: Git does not tell who made them, and \
             agents in one folder share them.\n\
             \nTerminal 2: Codex, working\n\
             \x20 folder: /w/api\n  branch: develop\n  uncommitted changes: 2\n\
             \x20   ? a.rs\n    M b.rs\n\
             \nTerminal 3: Codex, status not reported\n\
             \x20 folder: /tmp\n  not a Git repository\n\
             \nTerminal 4: Codex, done\n\
             \x20 folder: /broken\n  changes unknown: no access\n"
        );
    }

    #[test]
    fn alone_it_says_so() {
        let found = Agents {
            you: 1,
            others: vec![],
        };
        let text = describe(&found, |_| unreachable!());
        assert_eq!(text, "You are in terminal 1.\nNo other agent is running.\n");
    }
}

#[cfg(test)]
mod orchestration_tests {
    use super::*;
    use verify_core::terminal::agents::Worker;

    // A shell function stands in for Git and prints each word it is given.
    #[cfg(unix)]
    #[test]
    fn the_recovery_command_gives_the_shell_each_name_as_one_word() {
        let folder = "/w/it's a; $(false) folder";
        let branch = "a&b$HOME'c";
        let script = format!(
            "git() {{ printf '%s\\n' \"$@\"; }}\n{}",
            recovery(folder, branch)
        );
        let out = std::process::Command::new("sh")
            .args(["-c", &script])
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            format!("worktree\nremove\n{folder}\nbranch\n-d\n{branch}\n")
        );
    }

    #[test]
    fn what_wait_prints_marks_a_report_as_a_claim_and_names_each_state() {
        let worker = |folder: &str, state| Worker {
            folder: folder.into(),
            tab: Some(2),
            state,
            fresh: true,
        };
        let told = tidings(&News {
            reports: vec![("/w/a".into(), "done".into())],
            workers: vec![
                worker("/w/a", WorkerState::Running(Some(Activity::AwaitingReply))),
                worker("/w/b", WorkerState::Gone),
                worker("/w/c", WorkerState::Left),
            ],
            closable: 0,
        });
        assert_eq!(
            told,
            "Report of the worker in /w/a (its claim, not proof: check it):\ndone\n\n\
             - /w/a: waiting for the user: ask them to answer in its terminal\n\
             - /w/b: its terminal ended\n\
             - /w/c: its agent left, its shell is still open\n"
        );
        assert_eq!(tidings(&News::default()), "No worker is open.\n");
        assert_eq!(
            tidings(&News {
                closable: 2,
                ..News::default()
            }),
            "No worker is open.\nWorkers that can be closed: 2. Run pr00fview --agents close \
             once you have what you need from them.\n"
        );
        assert_eq!(
            farewell(&Closed {
                folders: vec!["/w/a".into()],
                unread: 1,
            }),
            "Closed the worker in /w/a.\nWorktrees and branches are kept, with their \
             commits.\nUnread reports are kept: run pr00fview --agents wait to read them.\n"
        );
    }
}

#[cfg(test)]
mod brief_tests {
    use super::*;

    #[test]
    fn a_worker_gets_the_users_instructions_after_the_built_in_ones() {
        let plain = brief("Add x", "feat/x", None);
        assert!(!plain.contains("From the user"));
        assert_eq!(
            brief("Add x", "feat/x", Some("Skip reviews.")),
            format!("{plain}\n## From the user, for every worker\n\nSkip reviews.\n")
        );
    }
}
