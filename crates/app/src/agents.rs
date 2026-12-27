//! `pr00fview --agents`: what an agent in a terminal learns about the others, how it
//! writes to them, and how it opens, hears, checks and closes its workers. Its readers are
//! programs, so it speaks English only. It also keeps the task list of a project. A check shows facts and stops nothing.
use crate::{
    cli::TaskView,
    command_wait::{self, Before},
};
use pr00fview_core::{
    application::worktree_cleanup::{Kept, unused},
    domain::{
        agent::{Activity, AiFeature, possibly_stuck},
        commands::{Kind, Outcome},
        task_list::{TaskList, TaskState},
        terminal_overview::{Place, Tree, WorkerState as WorkerAt, place, worker_state},
    },
    ports::{
        git::{GitRead, Status},
        terminal::CommandEntry,
        worktree::{CreateError, RemoveError, Worktree, Worktrees},
    },
};
use std::{
    collections::{BTreeSet, HashMap},
    fmt::Write,
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use verify_core::{
    task_list,
    terminal::agents::{
        self, Agents, Closed, Commands, Error, News, Refusal, Refused, Told, WorkerState,
        WorkerStatus,
    },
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

/// The refusal of `feature` when the user turned it off, or why that cannot be known.
fn switched_off(feature: AiFeature, refused: Refused) -> Option<Error> {
    match agents::enabled(feature) {
        Ok(true) => None,
        Ok(false) => Some(Error::Spawn(refused)),
        Err(e) => Some(Error::Io(e)),
    }
}

/// The exit code of an `--agents` command while AI is switched off; nothing is done then.
pub fn refused_without_ai() -> Option<i32> {
    match agents::enabled(AiFeature::Agents) {
        Ok(true) => None,
        Ok(false) => {
            eprintln!("pr00fview: AI is switched off (Settings > AI)");
            Some(1)
        }
        Err(e) => Some(fail(&Error::Io(e))),
    }
}

/// How agents are told to use declared commands.
const USE_COMMANDS: &str = "Builds, tests, lint, installs, benchmarks and anything heavy or over \
    about 30 s go through the command queue (shows them in Commands). Check \
    `pr00fview --agents command list`. Reuse a matching --allow-args base with \
    `pr00fview --agents command run <label> --wait -- <args...>` (omit -- and args for fixed \
    commands). For a one-off shell line use `pr00fview --agents command once '<line>' --wait`. \
    Allow a long timeout. Ending the wait leaves it running. For missing \
    commands use `pr00fview --agents command set \
    <label> <line> --kind build|run|lint|check|test|debug`. Tell the user if approval is needed \
    and continue other work. Remove worktrees only via `pr00fview --agents worktree remove \
    <branch or folder>`.";

const READ_TASKS: &str = "Before adding a task, read the list (`pr00fview --agents task list`). \
    Reuse tasks or `pr00fview --agents task add <title> --batch <name>`, including subagent \
    work. Link with `spawn --task <number>`. The orchestrator marks verified tasks done.";

/// What a worker is told besides its task.
fn brief(task: &str, branch: &str, instructions: Option<&str>) -> String {
    let mut brief = format!(
        "# Task on branch {branch}\n\n{task}\n\n## How to work\n\n\
         - Commit in this worktree.\n\
         - Do not merge, push or touch other worktrees.\n\
         - Always finish by reporting, also when you failed or got blocked. Run \
         `pr00fview --agents report \"<what you did, the commit, what you checked, what is left>\"`\n\
         - {USE_COMMANDS}\n- {READ_TASKS}\n"
    );
    if let Some(instructions) = instructions {
        brief.push_str("\n## From the user, for every worker\n\n");
        brief.push_str(instructions);
        brief.push('\n');
    }
    brief
}

/// What `spawn` tells an orchestrator of the user's instructions for it. Nothing when it has
/// them already: planning on carried them, or an earlier `spawn` of a worker still open.
fn for_orchestrator(planning: bool, workers: usize, instructions: Option<&str>) -> Option<String> {
    let instructions = instructions.filter(|_| !planning && workers == 0)?;
    Some(format!(
        "## From the user, for the orchestrator\n\n{instructions}"
    ))
}

/// [`for_orchestrator`] for whoever asks from `env`, before its worker is opened.
fn orchestrator_words(env: &verify_core::terminal::Env) -> Option<String> {
    let planning = agents::list_with_planning(env).is_ok_and(|(_, planning)| planning);
    let workers = agents::status(env, None).map_or(0, |workers| workers.len());
    match agents::orchestrator_instructions_to_send() {
        Ok(instructions) => for_orchestrator(planning, workers, instructions.as_deref()),
        // The workers do not depend on them.
        Err(e) => {
            eprintln!("pr00fview: cannot read the instructions for orchestrators: {e}");
            None
        }
    }
}

pub fn spawn(branch: &str, task: &str, id: Option<u64>) -> i32 {
    let env = std::env::vars_os().collect();
    // Also refused by the service; asked here for one still running from an earlier version.
    if let Some(off) = switched_off(AiFeature::Spawn, Refused::SpawnOff) {
        return fail(&off);
    }
    // Asked first: nothing is opened for a task that is not there to do.
    let project = match id.map(open_task).transpose() {
        Ok(project) => project,
        Err(code) => return code,
    };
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
    let branch = match open(&env, branch, &saved) {
        Ok(branch) => branch,
        Err(code) => {
            // No worker will read it.
            let _ = std::fs::remove_file(&saved);
            return code;
        }
    };
    if let Some((id, project)) = id.zip(project) {
        link_task(&project, id, &branch);
    }
    0
}

/// The project of task `id`, which is left to do. `Err` with the exit code once it said why
/// no worker can take it.
fn open_task(id: u64) -> Result<PathBuf, i32> {
    let found = here().and_then(|at| {
        let tasks = task_list::load(&at.project)?;
        let open = tasks.tasks.iter().any(|t| t.id == id && !t.done);
        let waiting: Vec<String> = tasks
            .waiting_for(id)
            .iter()
            .map(|t| format!("{} ({})", t.id, t.title))
            .collect();
        Ok(open.then_some((at.project, waiting)))
    });
    match found {
        Ok(Some((project, waiting))) if waiting.is_empty() => Ok(project),
        Ok(Some((_, waiting))) => {
            eprintln!(
                "pr00fview: task {id} waits for unfinished tasks: {}; nothing was opened",
                waiting.join(", ")
            );
            Err(1)
        }
        Ok(None) => {
            eprintln!("pr00fview: this project has no task {id} left to do; nothing was opened");
            Err(1)
        }
        Err(e) => Err(unusable_list(&e)),
    }
}

/// The worker is open already: a list that cannot be written only warns.
fn link_task(project: &Path, id: u64, branch: &str) {
    let linked = task_list::change(project, |list| {
        let linked = list.link(id, branch);
        let early = list.left_before(id).filter(|_| linked);
        (
            linked,
            early.map(|(batch, left)| early_reminder(id, batch, &left)),
        )
    });
    match linked.map(|(linked, reminder)| {
        if let Some(reminder) = reminder {
            println!("{reminder}");
        }
        linked
    }) {
        Ok(true) => println!("Task {id} is linked to branch {branch}."),
        Ok(false) => eprintln!("pr00fview: task {id} is gone or done; it was not linked"),
        Err(e) => eprintln!("pr00fview: the task list was not updated: {e}"),
    }
}

/// What the agent is told when task `id` starts while an earlier batch has tasks left.
fn early_reminder(id: u64, batch: &str, left: &[u64]) -> String {
    let left = numbers(left.iter().copied());
    format!(
        "Reminder: task {id} is in a later batch, and batch {batch} is not done yet (tasks \
         {left}). Finish and verify those first, or mark them done if they are."
    )
}

/// Creates the worktree of `branch` and opens a worker in it on the task of `saved`. Gives
/// the branch it is on, or the exit code once it said why there is none.
fn open(env: &verify_core::terminal::Env, branch: &str, saved: &Path) -> Result<String, i32> {
    // Asked first: nothing is created for a terminal that could not be opened.
    if let Err(e) = agents::ready(env, saved) {
        return Err(fail(&e));
    }
    let git = verify_core::navigation::Project;
    let root = match std::env::current_dir() {
        Ok(root) => root,
        Err(e) => return Err(fail(&Error::Io(e))),
    };
    let plan = match git.plan(&root, branch, None) {
        Ok(plan) => plan,
        Err(e) => return Err(not_created(&e)),
    };
    // Its hooks are programs of the repository: the window asks before running them.
    if let Err(e) = git.create(&root, &plan, false) {
        return Err(not_created(&e));
    }
    let folder = plan.folder.display();
    let words = orchestrator_words(env);
    match agents::spawn(env, &plan.folder, saved) {
        Ok(counts) => {
            println!(
                "Opened a worker on branch {} in {folder}. Run pr00fview --agents wait to \
                 hear from it.",
                plan.branch
            );
            if let Some(counts) = counts {
                println!("{counts}");
            }
            if let Some(words) = words {
                println!("\n{words}");
            }
            Ok(plan.branch)
        }
        Err(e) => {
            eprintln!(
                "pr00fview: the worktree {folder} was created, with no worker in it. To try \
                 again, remove it first: {}",
                recovery(&plan.folder.to_string_lossy(), &plan.branch)
            );
            Err(fail(&e))
        }
    }
}

/// How to remove the worktree of a worker that was not opened.
#[cfg(not(windows))]
fn recovery(folder: &str, branch: &str) -> String {
    use crate::shell::quoted;
    format!(
        "pr00fview --agents worktree remove {} && git branch -d {}",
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
            format!("\npr00fview --agents worktree remove {folder}\ngit branch -d {branch}")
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
            // The report itself arrived: a list that cannot be written only warns.
            if let Err(e) = mark_reported() {
                eprintln!("pr00fview: the task list was not updated: {e}");
            }
            0
        }
        Err(e) => fail(&e),
    }
}

/// The project the command was called in, by its main folder, and the branch checked out.
/// A folder outside Git is a project of its own.
fn here() -> io::Result<Place> {
    let folder = std::env::current_dir()?;
    Ok(place(&folder, &trees(&folder)?))
}

/// The worktrees of the repository of `folder`; none outside Git.
fn trees(folder: &Path) -> io::Result<Vec<Tree>> {
    let listed = match verify_core::navigation::Project.list(folder) {
        Err(e) if e.kind() == io::ErrorKind::Unsupported => Vec::new(),
        // Its tasks must not be filed under a folder that only looks outside Git.
        listed => listed?,
    };
    Ok(listed
        .into_iter()
        .map(|t| Tree {
            folder: t.folder,
            branch: t.branch,
            main: t.main,
        })
        .collect())
}

/// The tasks of the branch a worker reports from show it.
fn mark_reported() -> io::Result<()> {
    let at = here()?;
    let Some(branch) = at.branch else {
        return Ok(());
    };
    // Nothing is written for a project without such a task.
    if task_list::load(&at.project)?.report(&branch) {
        task_list::change(&at.project, |list| list.report(&branch))?;
    }
    Ok(())
}

pub fn task_add(title: &str, batch: Option<&str>, branch: Option<&str>, after: &[u64]) -> i32 {
    let added = here().and_then(|at| {
        task_list::change(&at.project, |list| {
            let added = list.add_after(title, batch, branch, after);
            added.map(|id| {
                let task = id.and_then(|id| list.tasks.iter().find(|t| t.id == id));
                task.map(|t| (t.id, t.batch.clone()))
            })
        })
    });
    match added {
        Ok(Ok(Some((id, batch)))) => {
            println!(
                "Added task {id} to batch {batch}. Run pr00fview --agents task done {id} once \
                 it is finished."
            );
            0
        }
        Ok(Ok(None)) => {
            eprintln!("pr00fview: the title or the batch has nothing to show");
            1
        }
        Ok(Err(unknown)) => {
            eprintln!("pr00fview: this project has no task {unknown}; nothing was added");
            1
        }
        Err(e) => unusable_list(&e),
    }
}

/// Tasks listed without `--all`: a long project must not fill an agent's context.
const MAX_TASKS: usize = 100;

pub fn task_list(view: &TaskView) -> i32 {
    let at = match here() {
        Ok(at) => at,
        Err(e) => return unusable_list(&e),
    };
    let tasks = match task_list::load(&at.project) {
        Ok(tasks) => tasks,
        Err(e) => return unusable_list(&e),
    };
    let workers = branch_workers();
    if workers.is_none() && !tasks.tasks.is_empty() {
        println!("No terminal can be asked from here: states are only what was recorded.");
    }
    let (workers, planning) = workers.unwrap_or_default();
    if planning {
        println!(
            "Parallel planning is on. Check dependencies and active workers before assigning independent tasks from the next ready batch."
        );
    }
    print!("{}", task_lines(&tasks, &workers, view));
    0
}

/// How the workers of each branch are, as far as this terminal can ask: the caller, the
/// other agents and the workers it spawned. `None` outside a Pr00fview terminal.
fn branch_workers() -> Option<(HashMap<String, WorkerAt>, bool)> {
    let env = std::env::vars_os().collect();
    let (agents, planning) = agents::list_with_planning(&env).ok()?;
    let spawned = agents::status(&env, None).unwrap_or_default();
    let folder = std::env::current_dir().ok()?;
    let trees = trees(&folder).ok()?;
    let others = agents
        .others
        .into_iter()
        .filter_map(|p| Some((p.folder?, p.presence.activity)));
    let spawned = spawned.into_iter().filter_map(|w| match w.state {
        WorkerState::Running(activity) => Some((w.folder, activity)),
        WorkerState::Starting => Some((w.folder, Some(Activity::Working))),
        WorkerState::Left | WorkerState::Gone => None,
    });
    let mut found: HashMap<String, Vec<Option<Activity>>> = HashMap::new();
    let own = (folder.clone(), Some(Activity::Working));
    for (folder, activity) in others.chain(spawned).chain([own]) {
        if let Some(branch) = place(&resolved(folder), &trees).branch {
            found.entry(branch).or_default().push(activity);
        }
    }
    let states = found.into_iter();
    Some((
        states.map(|(b, all)| (b, worker_state(all))).collect(),
        planning,
    ))
}

fn task_lines(list: &TaskList, workers: &HashMap<String, WorkerAt>, view: &TaskView) -> String {
    if list.tasks.is_empty() {
        return "No task in this project.\n".into();
    }
    let mut out = String::new();
    let (mut hidden_batches, mut hidden_tasks, mut shown, mut cut) = (0, 0, 0, 0);
    for batch in list.batches() {
        match view {
            TaskView::Batch(name) if batch.name != name => continue,
            TaskView::Open if batch.finished => {
                hidden_batches += 1;
                hidden_tasks += batch.tasks.len();
                continue;
            }
            TaskView::Pending if batch.finished => continue,
            _ => {}
        }
        let done = batch.tasks.iter().filter(|t| t.done).count();
        let _ = writeln!(
            out,
            "Batch {} ({done} of {} done):",
            batch.name,
            batch.tasks.len()
        );
        for task in batch.tasks {
            if matches!(view, TaskView::Open | TaskView::Pending) && task.done {
                continue;
            }
            if matches!(view, TaskView::Open | TaskView::Pending) && shown == MAX_TASKS {
                cut += 1;
                continue;
            }
            shown += 1;
            let branch = task.branch.as_deref();
            let worker = branch.and_then(|b| workers.get(b).copied());
            let state = match task.state(worker) {
                TaskState::Pending => "pending",
                TaskState::InProgress => "in progress",
                TaskState::NeedsYou => "needs you",
                TaskState::Reported => "reported",
                TaskState::Done => "done",
            };
            let branch = branch.map(|b| format!(", {b}")).unwrap_or_default();
            let waiting = match task.done {
                true => Vec::new(),
                false => list.waiting_for(task.id),
            };
            let waiting = match waiting.is_empty() {
                true => String::new(),
                false => format!(" (waits for {})", numbers(waiting.iter().map(|t| t.id))),
            };
            let _ = writeln!(
                out,
                "- {} [{state}{branch}] {}{waiting}",
                task.id, task.title
            );
        }
    }
    if cut > 0 {
        let _ = writeln!(
            out,
            "{cut} more tasks are not shown: task list --batch <name> shows one batch."
        );
    }
    if hidden_batches > 0 {
        let _ = writeln!(
            out,
            "Finished batches not shown: {hidden_batches}, with {hidden_tasks} tasks. \
             task list --batch <name> shows one, --all every task."
        );
    }
    if out.is_empty() {
        out.push_str("No batch of that name.\n");
    }
    out
}

pub fn task_done(id: u64) -> i32 {
    let finished = here().and_then(|at| {
        task_list::change(&at.project, |list| {
            let left = list.tasks.iter().any(|t| !t.done);
            let ready = list.finish(id);
            let last = left && list.tasks.iter().all(|t| t.done);
            ready.map(|ready| (ready, last))
        })
    });
    match finished {
        Ok(Some((ready, last))) => {
            println!("Task {id} is done.");
            if !ready.is_empty() {
                println!("Now ready: {}.", numbers(ready.into_iter()));
            }
            if last {
                warn_leftover_worktrees();
            }
            0
        }
        Ok(None) => {
            eprintln!("pr00fview: this project has no task {id}");
            1
        }
        Err(e) => unusable_list(&e),
    }
}

fn numbers(ids: impl Iterator<Item = u64>) -> String {
    let ids: Vec<String> = ids.map(|id| id.to_string()).collect();
    ids.join(", ")
}

fn unusable_list(error: &io::Error) -> i32 {
    eprintln!("pr00fview: the task list could not be used: {error}");
    1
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

/// Files of a worktree named in a reason.
const MAX_NAMED: usize = 5;

/// A path as it compares with the others.
fn resolved(folder: PathBuf) -> PathBuf {
    folder.canonicalize().map_or(folder, plain)
}

/// Where the command is called from, the worktrees of its repository and the folders with a
/// terminal. `Err` with the exit code once it said why they cannot be known.
fn surroundings() -> Result<(PathBuf, Vec<Worktree>, Vec<PathBuf>), i32> {
    let env = std::env::vars_os().collect();
    let failed = |e: io::Error| {
        eprintln!("pr00fview: the worktrees cannot be read: {e}");
        1
    };
    // Without them nothing can be called unused.
    let terminals = agents::folders(&env).map_err(|e| fail(&e))?;
    let terminals = terminals.into_iter().map(resolved).collect();
    let root = command_folder().map_err(failed)?;
    let listed = verify_core::navigation::Project
        .list(&root)
        .map_err(failed)?;
    Ok((root, listed, terminals))
}

pub fn worktree_list() -> i32 {
    let (root, listed, terminals) = match surroundings() {
        Ok(found) => found,
        Err(code) => return code,
    };
    print!("{}", worktree_lines(&root, listed, &terminals));
    0
}

/// Once no task is left: the linked worktrees that can be removed or hold unfinished work.
/// The task is done already, so what cannot be read only warns.
fn warn_leftover_worktrees() {
    use verify_core::navigation::Project;
    let listing = command_folder().and_then(|root| Ok((Project.list(&root)?, root)));
    let (listed, root) = match listing {
        Ok(found) => found,
        // Outside Git there are none, and nothing to say.
        Err(e) if e.kind() == io::ErrorKind::Unsupported => return,
        Err(e) => return eprintln!("pr00fview: the worktrees cannot be read: {e}"),
    };
    let main = listed.iter().find(|w| w.main);
    let main = main.map_or_else(|| root.clone(), |w| w.folder.clone());
    let linked: Vec<_> = listed.into_iter().filter(|w| !w.main).collect();
    if linked.is_empty() {
        return;
    }
    // Without them nothing is called unused.
    let terminals = match agents::folders(&std::env::vars_os().collect()) {
        Ok(folders) => Some(folders.into_iter().map(resolved).collect::<Vec<_>>()),
        Err(Error::Outside) => None,
        Err(e) => {
            fail(&e);
            None
        }
    };
    let mut out = String::new();
    for worktree in linked {
        let folder = resolved(worktree.folder);
        let asked = || Ok(terminals.clone().unwrap_or_default());
        let verdict = match unused(&Project, &root, &folder, asked) {
            Ok(_) if terminals.is_some() => "unused, can be removed".into(),
            Ok(_) => "merged, with nothing uncommitted; open terminals are unknown".into(),
            Err(why @ Kept::Uncommitted(_)) => reason(&why),
            // Another reason may come first, such as being on no branch or being the one
            // this is asked from: ask what it holds from the main worktree.
            Err(_) => match held(&main, &folder) {
                Some(why) => why,
                None => continue,
            },
        };
        let branch = worktree.branch.as_deref().unwrap_or("no branch");
        let _ = writeln!(out, "- {} [{branch}]: {verdict}", folder.display());
    }
    if !out.is_empty() {
        print!("No task is left. Worktrees left over (nothing was removed):\n{out}");
    }
}

/// The work that would be left behind in `folder`, asked from the main worktree.
fn held(main: &Path, folder: &Path) -> Option<String> {
    let git = verify_core::navigation::Project;
    match git.loss(main, folder) {
        Ok(loss) if !loss.changed.is_empty() => Some(reason(&Kept::Uncommitted(loss.changed))),
        Err(why @ RemoveError::Unfinished) => Some(reason(&Kept::Refused(why))),
        // Git is not asked what a locked one would lose: read its changes.
        Err(RemoveError::Locked) => {
            let entries = git.status(folder).ok()?.entries;
            let changed: BTreeSet<PathBuf> = entries.into_iter().map(|e| e.path).collect();
            let changed: Vec<PathBuf> = changed.into_iter().collect();
            (!changed.is_empty()).then(|| {
                let files = named(&changed);
                format!("it is locked and has uncommitted or untracked files: {files}")
            })
        }
        _ => None,
    }
}

/// Each worktree, and whether it is unused.
fn worktree_lines(root: &Path, listed: Vec<Worktree>, terminals: &[PathBuf]) -> String {
    let git = verify_core::navigation::Project;
    let mut out = String::new();
    for worktree in listed {
        let folder = resolved(worktree.folder);
        let branch = worktree.branch.as_deref().unwrap_or("no branch");
        let verdict = match unused(&git, root, &folder, || Ok(terminals.to_vec())) {
            Ok(_) => "unused, can be removed".into(),
            Err(why) => format!("kept, {}", reason(&why)),
        };
        let _ = writeln!(out, "- {} [{branch}]: {verdict}", folder.display());
    }
    out
}

pub fn worktree_remove(target: &str) -> i32 {
    // Removing what a worker left is part of closing it.
    if let Some(off) = switched_off(AiFeature::Close, Refused::CloseOff) {
        return fail(&off);
    }
    let (root, listed, _) = match surroundings() {
        Ok(found) => found,
        Err(code) => return code,
    };
    let folder = match removed_folder(target, listed) {
        Ok(folder) => folder,
        Err(why) => {
            eprintln!("pr00fview: nothing was removed: {why}");
            return 1;
        }
    };
    let git = verify_core::navigation::Project;
    let env = std::env::vars_os().collect();
    // Asked again, after what Git says: one may have been opened meanwhile.
    let terminals = || {
        let folders = agents::folders(&env).map_err(|e| io::Error::other(format!("{e:?}")))?;
        Ok(folders.into_iter().map(resolved).collect())
    };
    let done = unused(&git, &root, &folder, terminals).and_then(|loss| {
        git.remove(&root, &folder, &loss).map_err(Kept::Refused)?;
        Ok(loss)
    });
    match done {
        Ok(loss) => {
            let branch = loss.branch.unwrap_or_default();
            println!(
                "Removed the worktree {}. The branch {branch} is kept.",
                folder.display()
            );
            if !loss.leftovers.is_empty() {
                println!("Discarded tool leftovers: {}", named(&loss.leftovers));
            }
            if !loss.ignored.is_empty() {
                println!("Its ignored files went with it: {}", named(&loss.ignored));
            }
            forget_commands(&folder);
            0
        }
        Err(why) => {
            eprintln!("pr00fview: {} was kept: {}", folder.display(), reason(&why));
            1
        }
    }
}

/// Prunes the commands declared in the removed `folder`. The worktree is gone either way.
fn forget_commands(folder: &Path) {
    let env = std::env::vars_os().collect();
    match agents::forget_commands(&env, folder) {
        Ok((forgotten, kept)) => {
            if forgotten > 0 {
                println!(
                    "Commands declared there, now pruned: {forgotten}. \
                     The repository keeps its approvals."
                );
            }
            if kept > 0 {
                println!(
                    "Queued or running commands there, kept: {kept}. See `command list --all`."
                );
            }
        }
        Err(why) => eprintln!(
            "pr00fview: the commands declared there were not pruned: {}",
            explain(&why)
        ),
    }
}

/// The worktree `target` names, to be removed. A branch and a folder of two different ones
/// name neither: nothing is deleted on a guess.
fn removed_folder(target: &str, listed: Vec<Worktree>) -> Result<PathBuf, String> {
    let path = resolved(std::path::absolute(target).map_err(|e| e.to_string())?);
    let worktrees: Vec<(Option<String>, PathBuf)> = listed
        .into_iter()
        .map(|w| (w.branch, resolved(w.folder)))
        .collect();
    let branch = worktrees.iter().find(|w| w.0.as_deref() == Some(target));
    match branch {
        Some((_, folder)) if *folder != path && worktrees.iter().any(|w| w.1 == path) => {
            Err(format!(
                "{target} is the branch of {} and also the folder {}; give the folder of the \
                 one you mean, as a full path or starting with ./",
                folder.display(),
                path.display()
            ))
        }
        Some((_, folder)) => Ok(folder.clone()),
        None => Ok(path),
    }
}

fn named(files: &[PathBuf]) -> String {
    let mut named: Vec<String> = files
        .iter()
        .take(MAX_NAMED)
        .map(|f| f.display().to_string())
        .collect();
    if let Some(rest) = files.len().checked_sub(MAX_NAMED).filter(|n| *n > 0) {
        named.push(format!("and {rest} more"));
    }
    named.join(", ")
}

fn reason(why: &Kept) -> String {
    match why {
        Kept::Terminal(folder) => format!(
            "a terminal is open in it, or a declared command is queued or running there ({})",
            folder.display()
        ),
        Kept::Detached => "it is on no branch".into(),
        Kept::NoCurrentBranch => "no branch is checked out where you are".into(),
        Kept::Unmerged { branch, into } => {
            format!("its branch {branch} is not merged into {into}")
        }
        Kept::Uncommitted(files) => {
            format!("it has uncommitted or untracked files: {}", named(files))
        }
        Kept::Unwatched(files) => format!(
            "it has files that may hold changes Git was told not to look at: {}",
            named(files)
        ),
        Kept::Repositories(folders) => format!(
            "an ignored folder of it holds a repository of its own: {}",
            named(folders)
        ),
        Kept::Refused(error) => match error {
            RemoveError::Unknown => "it is no worktree of this repository".into(),
            RemoveError::Main => "it is the main worktree".into(),
            RemoveError::Locked => "it is locked".into(),
            RemoveError::Open => "you are in it".into(),
            RemoveError::Holds(other) => {
                format!("another worktree is inside it: {}", other.display())
            }
            RemoveError::Missing => "its folder is gone".into(),
            RemoveError::Unfinished => "a merge, rebase or cherry-pick is unfinished in it".into(),
            RemoveError::Modified(files) => {
                format!("it has uncommitted or untracked files: {}", named(files))
            }
            RemoveError::Unreachable(_) => "nothing else would keep its commits".into(),
            RemoveError::Changed => "it changed while it was being looked at".into(),
            RemoveError::Git(said) => said.clone(),
        },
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

/// The folder commands are declared for and run in: where it is called from.
fn command_folder() -> io::Result<PathBuf> {
    Ok(plain(std::env::current_dir()?.canonicalize()?))
}

/// Without the `\\?\` prefix Windows gives a resolved path, which `cmd` cannot run in.
fn plain(folder: PathBuf) -> PathBuf {
    let Some(rest) = folder.to_str().and_then(|f| f.strip_prefix(r"\\?\")) else {
        return folder;
    };
    match rest.strip_prefix(r"UNC\") {
        Some(share) => format!(r"\\{share}").into(),
        None if rest.get(1..2) == Some(":") => rest.into(),
        None => folder,
    }
}

pub fn command_set(
    label: &str,
    line: &str,
    overrides: bool,
    kind: Option<Kind>,
    allow_args: bool,
) -> i32 {
    if allow_args && !pr00fview_core::domain::commands::accepts_args(line) {
        eprintln!(
            "pr00fview: --allow-args requires a simple executable and fixed words without shell syntax"
        );
        return 2;
    }
    let declare = if allow_args {
        agents::declare_with_args
    } else {
        agents::declare
    };
    let env = std::env::vars_os().collect();
    let done = command_folder()
        .map_err(Error::Io)
        .and_then(|folder| declare(&env, &folder, label, line, overrides, kind));
    match done {
        Ok(id) => {
            println!(
                "Declared command {id}. Unless the user already approved this line for this \
                 repository, it runs only once they approve it in Pr00fview, under Commands; do \
                 not wait for that."
            );
            0
        }
        Err(e) => fail(&e),
    }
}

pub fn command_once(line: &str, wait: bool, verbose: bool) -> i32 {
    let env = std::env::vars_os().collect();
    let queued = command_folder()
        .map_err(Error::Io)
        .and_then(|folder| agents::command_once(&env, &folder, line));
    let id = match queued {
        Ok(id) => id,
        Err(e) => return fail(&e),
    };
    println!(
        "Queued one-off command {id}. Check Commands in Pr00fview for approval or to stop it."
    );
    if wait {
        wait_command(id, &Before::default(), verbose, || {
            agents::once_status(&env, id)
        })
    } else {
        0
    }
}

pub fn command_run(label: &str, wait: bool, verbose: bool, args: &[String]) -> i32 {
    if !pr00fview_core::domain::commands::valid_args(args) {
        eprintln!("pr00fview: at most 128 visible single-line arguments and 1024 characters total");
        return 2;
    }
    let env = std::env::vars_os().collect();
    let done = command_folder().map_err(Error::Io).and_then(|folder| {
        // Looked at first: an earlier outcome is not that of this run.
        let before = match wait {
            true => Before::of(agents::listed(&env)?),
            false => Before::default(),
        };
        let id = if args.is_empty() {
            agents::run_command(&env, &folder, label)?
        } else {
            agents::run_command_with_args(&env, &folder, label, args)?
        };
        Ok((id, before))
    });
    match done {
        Ok((id, before)) if wait => wait_command(id, &before, verbose, || agents::listed(&env)),
        Ok((id, _)) => {
            println!(
                "Queued command {id}. Run pr00fview --agents command list to see how it goes."
            );
            0
        }
        Err(e) => fail(&e),
    }
}

/// How often a waited command is looked at.
const LOOK: Duration = Duration::from_millis(500);

fn wait_command(
    id: u64,
    before: &Before,
    verbose: bool,
    poll: impl Fn() -> Result<Vec<CommandEntry>, Error>,
) -> i32 {
    let mut warned = false;
    let mut first = true;
    let list = || {
        if !std::mem::take(&mut first) {
            std::thread::sleep(LOOK);
        }
        poll()
    };
    let ended = command_wait::wait(id, before, list, |entry| {
        if !warned && entry.run.is_some_and(|run| run.overdue) {
            warned = true;
            println!(
                "Command {id} takes longer than usual; it goes on. Stop it with pr00fview \
                 --agents command stop {id} only if it is hung."
            );
        }
    });
    match ended {
        Ok(ended) => {
            let (said, code) = command_wait::outcome(id, &ended, verbose);
            print!("{said}");
            code
        }
        Err(e) => fail(&e),
    }
}

pub fn command_stop(id: u64) -> i32 {
    let env = std::env::vars_os().collect();
    match agents::stop_command(&env, id) {
        Ok(()) => {
            println!("Stopping command {id}.");
            0
        }
        Err(e) => fail(&e),
    }
}

pub fn command_list(all: bool) -> i32 {
    let env = std::env::vars_os().collect();
    let done = command_folder().map_err(Error::Io).and_then(|folder| {
        let entries = agents::listed_in(&env, &folder)?;
        Ok((folder, entries))
    });
    match done {
        Ok((folder, entries)) => {
            print!(
                "{}",
                listing_of(entries, (!all).then_some(folder.as_path()))
            );
            0
        }
        Err(e) => fail(&e),
    }
}

/// Only those of `folder`, the ones `command run` can name from there; all of them without.
fn listing_of(mut entries: Vec<CommandEntry>, folder: Option<&Path>) -> String {
    let total = entries.len();
    if let Some(folder) = folder {
        let folder = resolved(folder.to_owned());
        entries.retain(|e| resolved(e.declaration.folder.clone()) == folder);
    }
    let elsewhere = total - entries.len();
    let mut out = if entries.is_empty() && elsewhere > 0 {
        "No command is declared for this folder.\n".into()
    } else if folder.is_some() && !entries.is_empty() {
        compact_listing(&entries)
    } else {
        listing(&entries)
    };
    if elsewhere > 0 {
        let _ = writeln!(
            out,
            "Declared in other folders, not shown: {elsewhere}. command list --all shows them."
        );
    }
    out
}

fn compact_listing(entries: &[CommandEntry]) -> String {
    let mut out = String::new();
    for entry in entries {
        let d = &entry.declaration;
        let approval = if d.approved {
            "approved"
        } else {
            "needs approval"
        };
        let args = if d.allow_args { " --allow-args" } else { "" };
        let state = match entry.run {
            Some(run) if !run.running => "queued".into(),
            Some(run) => {
                let warning = if run.overdue { " overdue" } else { "" };
                format!("running {}{warning}", duration(run.elapsed))
            }
            None => match d.last {
                None => "idle".into(),
                Some(Outcome::Passed(_)) => "passed".into(),
                Some(Outcome::Failed(Some(code), _)) => format!("failed (exit {code})"),
                Some(Outcome::Failed(None, _)) => "failed".into(),
                Some(Outcome::Stopped(_)) => "stopped".into(),
            },
        };
        // Not declared in this folder yet, so it has no number.
        let (number, from) = match d.id {
            0 => ("-".into(), ", inherited"),
            id => (format!("{id}."), ""),
        };
        let _ = writeln!(
            out,
            "{number} {} [{}{args}, {approval}{from}, {state}] {}",
            d.label,
            d.kind.name(),
            crate::commands::summary(&d.command)
        );
    }
    out
}

fn listing(entries: &[CommandEntry]) -> String {
    if entries.is_empty() {
        return "No command is declared.\n".into();
    }
    let mut out = String::new();
    for entry in entries {
        let declared = &entry.declaration;
        let number = match declared.id {
            0 => "-".into(),
            id => format!("{id}."),
        };
        let _ = writeln!(
            out,
            "{number} {} in {}: {}",
            declared.label,
            declared.folder.display(),
            declared.command
        );
        if declared.allow_args {
            out.push_str("   accepts arguments after --\n");
            if entry.run.is_some() || declared.last.is_some() {
                let which = if entry.run.is_some() {
                    "current"
                } else {
                    "last"
                };
                let _ = writeln!(out, "   {which} arguments: {:?}", declared.args);
            }
        }
        let approval = match declared.approved {
            true => "approved",
            false => "waits for the user to approve it in Pr00fview",
        };
        let replaces = match declared.overrides {
            true => "; its button replaces the extension's",
            false => "",
        };
        // Said only when its label does not already.
        let listed_under = match declared.kind == Kind::of(&declared.label) {
            true => String::new(),
            false => format!("; listed under {}", declared.kind.name()),
        };
        let from = match declared.id {
            0 => "; inherited from the repository, declared here when it first runs",
            _ => "",
        };
        let _ = writeln!(out, "   {approval}{replaces}{listed_under}{from}");
        match entry.run {
            Some(run) if run.running => {
                let _ = write!(out, "   running for {}", duration(run.elapsed));
                if let Some(cpu) = run.cpu {
                    let _ = write!(out, ", CPU {}", duration(cpu));
                }
                if run.overdue {
                    out.push_str(", past its limit: judge whether it is hung");
                }
                out.push('\n');
            }
            Some(_) => out.push_str("   queued\n"),
            None => {}
        }
        let last = declared.last.map(|last| match last {
            Outcome::Passed(took) => format!("last run passed after {}", duration(took)),
            Outcome::Failed(Some(code), took) => {
                format!("last run failed (exit {code}) after {}", duration(took))
            }
            Outcome::Failed(None, took) => format!("last run failed after {}", duration(took)),
            Outcome::Stopped(took) => format!("last run stopped after {}", duration(took)),
        });
        let longest = declared
            .longest
            .map(|took| format!("longest passing run {}", duration(took)));
        let times: Vec<String> = last.into_iter().chain(longest).collect();
        if !times.is_empty() {
            let _ = writeln!(out, "   {}", times.join("; "));
        }
        if let Some(log) = &entry.log {
            let _ = writeln!(out, "   output: {}", log.display());
        }
    }
    out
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

fn tidings(news: &News) -> String {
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
const VERY_LONG: Duration = Duration::from_secs(15 * 60);

fn state_text(state: WorkerState) -> &'static str {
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
fn duration(time: Duration) -> String {
    let secs = time.as_secs();
    match (secs / 3600, secs / 60) {
        (0, 0) => format!("{secs} s"),
        (0, minutes) => format!("{minutes} min"),
        (hours, minutes) => format!("{hours} h {} min", minutes % 60),
    }
}

fn report_status(workers: &[WorkerStatus]) -> String {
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

fn commands(out: &mut String, commands: &Commands) {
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
        Error::Io(e) if e.kind() == io::ErrorKind::InvalidInput => e.to_string(),
        Error::Io(e) => format!("cannot reach the terminal service: {e}"),
        Error::Spawn(why) => match why {
            Refused::NoWindow => "open a Pr00fview window: it lists the terminals",
            Refused::UnknownSender => "your terminal is no longer running",
            Refused::UnsafePath => "the path of the task cannot be typed in a shell",
            Refused::Profile => {
                "the selected agent profile cannot be read: ask the user to fix profiles.json or \
                 choose No profile in the footer"
            }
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
                "the user turned off closing workers and removing worktrees, in Pr00fview's \
                 Settings > AI"
            }
            Refused::CommandsOff => {
                "the user turned off declared commands, in Pr00fview's Settings > AI"
            }
            Refused::InvalidCommand => {
                "a label is up to 40 characters and a command up to 300, each on one line with \
                 nothing hidden in it. Extra arguments require --allow-args"
            }
            Refused::TooManyCommands => {
                "no more commands can be declared; the user removes them in Pr00fview"
            }
            Refused::UnknownCommand => "no command of that label is declared for this folder",
            Refused::NotApproved => {
                "the user has not approved that command; they do it in Pr00fview, under Commands"
            }
            Refused::BusyCommand => "it is already queued or running",
            Refused::NotYourCommand => "no run of yours, or of a worker of yours, has that number",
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

    #[test]
    fn command_reuse_hint_is_shown_without_a_connection_error() {
        let hint = "Flint command already declared. Use pr00fview --agents command run suite --wait -- <args>";
        let invalid = Error::Io(io::Error::new(io::ErrorKind::InvalidInput, hint));
        assert_eq!(explain(&invalid), hint);

        let offline = Error::Io(io::Error::new(io::ErrorKind::ConnectionRefused, "offline"));
        assert_eq!(
            explain(&offline),
            "cannot reach the terminal service: offline"
        );
    }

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
    fn finished_batches_and_a_long_list_are_left_out_unless_asked_for() {
        let mut list = TaskList::default();
        list.add("old", Some("done"), None);
        list.finish(1);
        for _ in 0..=MAX_TASKS {
            list.add("new", Some("open"), None);
        }
        let shown = |view| task_lines(&list, &HashMap::new(), &view);
        let open = shown(TaskView::Open);
        assert!(!open.contains("old"), "{open}");
        assert!(open.contains("1 more tasks are not shown"), "{open}");
        assert!(
            open.contains("Finished batches not shown: 1, with 1 tasks."),
            "{open}"
        );
        assert!(shown(TaskView::All).contains("- 1 [done] old"));
        let one = shown(TaskView::Batch("done".into()));
        assert!(one.contains("old") && !one.contains("new"), "{one}");
        assert_eq!(
            shown(TaskView::Batch("none".into())),
            "No batch of that name.\n"
        );
        let mut list = TaskList::default();
        list.add("finished", Some("open"), None);
        list.finish(1);
        list.add("new (after 1)", Some("open"), None);
        let open = task_lines(&list, &HashMap::new(), &TaskView::Open);
        assert!(open.contains("Batch open (1 of 2 done)") && !open.contains("[done]"));
        assert!(open.contains("- 2 [pending] new (after 1)"));
        let all = task_lines(&list, &HashMap::new(), &TaskView::All);
        assert!(all.contains("[done] finished"));
        let pending = task_lines(&list, &HashMap::new(), &TaskView::Pending);
        assert!(
            !pending.contains("[done]") && !pending.contains("old"),
            "{pending}"
        );
        assert!(pending.contains("- 2 [pending] new"), "{pending}");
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

    // Shell functions stand in for Git and Pr00fview and print each word it is given.
    #[cfg(unix)]
    #[test]
    fn the_recovery_command_gives_the_shell_each_name_as_one_word() {
        let folder = "/w/it's a; $(false) folder";
        let branch = "a&b$HOME'c";
        let script = format!(
            "git() {{ printf '%s\\n' \"$@\"; }}\npr00fview() {{ shift; git \"$@\"; }}\n{}",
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
    fn a_worker_is_told_to_report_however_it_ends() {
        let told = brief("Do it.", "feat/x", None);
        assert!(told.contains("Always finish by reporting, also when you failed"));
        assert!(told.contains("pr00fview --agents report"));
        assert!(told.contains("pr00fview --agents command set"));
        assert!(told.contains("Before adding a task, read the list"));
        assert!(told.contains("pr00fview --agents task add"));
        assert!(told.contains("shows them in Commands"));
        assert!(told.contains("--allow-args"));
        assert!(told.contains("--wait -- <args...>"));
        assert!(told.contains("heavy or over about 30 s go through the command queue"));
        assert!(told.contains("command run <label> --wait"));
        assert!(told.contains("--kind build|run|lint|check|test"));
    }

    #[test]
    fn what_wait_says_of_a_worker_without_a_report_claims_nothing() {
        let told = tidings(&News {
            reports: vec![],
            silent: vec!["/w/a".into()],
            workers: vec![],
            closable: 0,
            overdue: vec![],
        });
        assert_eq!(
            told,
            "The worker in /w/a finished without a report: nothing says how it went.\n\n\
             No worker is open.\n"
        );
    }

    #[test]
    fn what_wait_prints_marks_a_report_as_a_claim_and_names_each_state() {
        let worker = |folder: &str, state| Worker {
            folder: folder.into(),
            tab: Some(2),
            state,
            fresh: true,
            since: Duration::ZERO,
        };
        let told = tidings(&News {
            reports: vec![("/w/a".into(), "done".into())],
            silent: vec![],
            workers: vec![
                worker("/w/a", WorkerState::Running(Some(Activity::AwaitingReply))),
                worker("/w/b", WorkerState::Gone),
                worker("/w/c", WorkerState::Left),
            ],
            closable: 0,
            overdue: vec![],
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
mod status_tests {
    use super::*;
    use verify_core::terminal::agents::{Commands, Process, Worker, WorkerStatus};

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    fn worker(folder: &str, state: WorkerState, commands: Commands) -> WorkerStatus {
        WorkerStatus {
            folder: folder.into(),
            tab: Some(2),
            state,
            since: Some(secs(1500)),
            quiet: Some(secs(200)),
            commands,
        }
    }

    #[test]
    fn status_shows_facts_and_points_out_a_long_command_with_little_cpu() {
        let process = |depth, command: &str, elapsed, cpu| Process {
            depth,
            command: command.into(),
            elapsed: secs(elapsed),
            cpu: secs(cpu),
        };
        let working = WorkerState::Running(Some(Activity::Working));
        let text = report_status(&[
            worker(
                "/w/a",
                working,
                Commands::Running {
                    list: vec![
                        process(0, "cargo test", 1440, 300),
                        process(1, "target/deps/it", 1440, 12),
                        process(0, "sleep 1", 40, 0),
                    ],
                    helpers: 2,
                    more: 0,
                },
            ),
            worker(
                "/w/b",
                working,
                Commands::Running {
                    list: vec![],
                    helpers: 0,
                    more: 0,
                },
            ),
            worker("/w/c", working, Commands::Unavailable),
            worker("/w/d", WorkerState::Left, Commands::NoAgent),
        ]);
        assert_eq!(
            text,
            "- /w/a: working for 25 min; its terminal printed nothing for 3 min\n\
             \x20   cargo test (running 24 min, CPU 5 min)\n\
             \x20     target/deps/it (running 24 min, CPU 12 s): possibly stuck, long with little CPU\n\
             \x20   sleep 1 (running 40 s, CPU 0 s)\n\
             \x20   not listed: 2 processes that started with the agent, such as MCP servers\n\
             - /w/b: working for 25 min; its terminal printed nothing for 3 min\n\
             \x20   no command is running below its agent\n\
             - /w/c: working for 25 min; its terminal printed nothing for 3 min\n\
             \x20   the commands it runs cannot be read on this system\n\
             - /w/d: its agent left, its shell is still open; its terminal printed nothing for 3 min\n\
             These are facts, not a verdict: a command may wait on purpose. Nothing was stopped.\n"
        );
        assert_eq!(report_status(&[]), "No worker is open.\n");
    }

    #[test]
    fn a_list_that_was_cut_says_how_many_are_missing() {
        let text = |more| {
            report_status(&[worker(
                "/w/a",
                WorkerState::Running(None),
                Commands::Running {
                    list: vec![],
                    helpers: 0,
                    more,
                },
            )])
        };
        assert!(text(3).contains("    and 3 more processes, not listed\n"));
        assert!(!text(0).contains("more processes"));
        assert!(!text(3).contains("no command is running"));
    }

    #[test]
    fn wait_points_to_status_once_a_worker_has_worked_very_long() {
        let told = |since, activity| {
            tidings(&News {
                workers: vec![Worker {
                    folder: "/w/a".into(),
                    tab: Some(2),
                    state: WorkerState::Running(Some(activity)),
                    fresh: false,
                    since: secs(since),
                }],
                ..News::default()
            })
        };
        assert_eq!(told(60, Activity::Working), "- /w/a: working\n");
        assert_eq!(told(3600, Activity::Done), "- /w/a: finished its turn\n");
        assert_eq!(
            told(1320, Activity::Working),
            "- /w/a: working for 22 min; see what it runs with pr00fview --agents status\n"
        );
    }
}

#[cfg(test)]
mod brief_tests {
    use super::*;
    use pr00fview_core::{domain::commands::Declaration, ports::terminal::Progress};

    #[test]
    fn a_worker_gets_the_users_instructions_after_the_built_in_ones() {
        let plain = brief("Add x", "feat/x", None);
        assert!(!plain.contains("From the user"));
        assert_eq!(
            brief("Add x", "feat/x", Some("Skip reviews.")),
            format!("{plain}\n## From the user, for every worker\n\nSkip reviews.\n")
        );
    }

    #[test]
    fn an_orchestrator_gets_the_users_instructions_once() {
        let told = for_orchestrator(false, 0, Some("Ask first.")).unwrap();
        assert_eq!(told, "## From the user, for the orchestrator\n\nAsk first.");
        // Planning carried them, or an earlier spawn printed them.
        assert_eq!(for_orchestrator(true, 0, Some("Ask first.")), None);
        assert_eq!(for_orchestrator(false, 1, Some("Ask first.")), None);
        assert_eq!(for_orchestrator(false, 0, None), None);
    }

    fn entry(approved: bool, run: Option<Progress>) -> CommandEntry {
        CommandEntry {
            declaration: Declaration {
                allow_args: false,
                args: vec![],
                id: 3,
                folder: "/w/a".into(),
                label: "test".into(),
                command: "make test".into(),
                overrides: true,
                kind: Kind::Test,
                approved,
                longest: Some(Duration::from_secs(180)),
                last: Some(Outcome::Failed(Some(2), Duration::from_secs(12))),
            },
            run,
            log: Some("/s/3.log".into()),
            tabs: None,
        }
    }

    #[test]
    fn command_list_defaults_to_one_line_and_all_keeps_details() {
        let mut reusable = entry(false, None);
        reusable.declaration.allow_args = true;
        reusable.declaration.args = vec!["unit".into()];
        let folder = reusable.declaration.folder.clone();
        assert_eq!(
            listing_of(vec![reusable.clone()], Some(&folder)),
            "3. test [test --allow-args, needs approval, failed (exit 2)] make test\n"
        );
        let all = listing_of(vec![reusable], None);
        assert!(all.contains("last arguments: [\"unit\"]") && all.contains("3.log"));
    }

    #[test]
    fn compact_commands_hide_fixed_and_per_run_arguments() {
        let mut item = entry(true, None);
        item.declaration.command = "./flint test --locked -p private".into();
        item.declaration.allow_args = true;
        item.declaration.args = vec!["filter".into()];
        let entries = [item];
        let full = listing(&entries);
        assert!(full.contains("./flint test --locked -p private"));
        assert!(full.contains(r#"last arguments: ["filter"]"#));
        let compact = compact_listing(&entries);
        assert!(compact.contains("--allow-args"));
        assert!(compact.ends_with("] ./flint test\n"), "{compact}");
        assert!(!compact.contains("filter"));
    }

    #[test]
    fn a_command_is_listed_with_its_state_its_times_and_its_log() {
        assert_eq!(listing(&[]), "No command is declared.\n");
        let mut inherited = entry(true, None);
        inherited.declaration.id = 0;
        let full = listing(std::slice::from_ref(&inherited));
        assert!(full.starts_with("- "), "{full}");
        assert!(full.contains("; inherited from the repository"), "{full}");
        let compact = compact_listing(&[inherited]);
        assert!(compact.starts_with("- "), "{compact}");
        assert!(compact.contains("approved, inherited, "), "{compact}");
        assert_eq!(
            listing(&[entry(false, None)]),
            "3. test in /w/a: make test\n   waits for the user to approve it in Pr00fview; \
             its button replaces the extension's\n   last run failed (exit 2) after 12 s; \
             longest passing run 3 min\n   output: /s/3.log\n"
        );
        let run = Progress {
            running: true,
            elapsed: Duration::from_secs(250),
            cpu: Some(Duration::from_secs(12)),
            overdue: true,
        };
        assert!(listing(&[entry(true, Some(run))]).contains(
            "   running for 4 min, CPU 12 s, past its limit: judge whether it is hung\n"
        ));
        let queued = Progress {
            running: false,
            ..run
        };
        assert!(listing(&[entry(true, Some(queued))]).contains("   queued\n"));
        let compact = compact_listing(&[entry(true, Some(run)), entry(true, Some(queued))]);
        assert!(compact.contains("approved, running 4 min overdue"));
        assert!(compact.contains("approved, queued"));
        let told = tidings(&News {
            overdue: vec![entry(true, Some(run))],
            ..News::default()
        });
        assert!(
            told.contains("Passed its limit and still running"),
            "{told}"
        );
        assert!(told.contains("--agents command stop 3"), "{told}");
        let mut other = entry(true, None);
        other.declaration.label = "unit".into();
        assert!(listing(&[other]).contains("; listed under test\n"));
    }
}

#[cfg(test)]
mod folder_tests {
    use super::*;

    #[test]
    fn a_resolved_windows_folder_is_one_cmd_can_run_in() {
        for (resolved, usable) in [
            (r"\\?\C:\work\app", r"C:\work\app"),
            (r"\\?\UNC\host\share\app", r"\\host\share\app"),
            (r"\\?\Volume{1}\app", r"\\?\Volume{1}\app"),
            ("/home/me/app", "/home/me/app"),
        ] {
            assert_eq!(plain(resolved.into()), PathBuf::from(usable), "{resolved}");
        }
    }
}
