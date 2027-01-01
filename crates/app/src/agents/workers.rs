//! Opening a worker with its brief, and the report it sends back.
use super::{fail, numbers, switched_off, unusable_list};
use pr00fview_core::{
    domain::{
        agent::AiFeature,
        terminal_overview::{Place, Tree, place},
    },
    ports::worktree::{CreateError, Worktrees},
};
use std::{
    io,
    path::{Path, PathBuf},
};
use verify_core::{
    task_list,
    terminal::agents::{self, Error, Refused},
};

/// How agents are told to use declared commands.
pub(super) const USE_COMMANDS: &str = "Builds, tests, lint, installs, benchmarks and anything heavy or over \
    about 30 s go through the command queue (shows them in Commands). Check \
    `pr00fview --agents command list`. Reuse a matching --allow-args base with \
    `pr00fview --agents command run <label> --wait -- <args...>` (omit -- and args for fixed \
    commands). For a one-off shell line use `pr00fview --agents command once '<line>' --wait`. \
    Allow a long timeout. Ending the wait leaves it running. For missing \
    commands use `pr00fview --agents command set \
    <label> <line> --kind build|run|lint|check|test|debug|install`. Tell the user if approval is needed \
    and continue other work. Remove worktrees only via `pr00fview --agents worktree remove \
    <branch or folder>`.";

pub(super) const READ_TASKS: &str = "Before adding a task, read the list (`pr00fview --agents task list`). \
    Reuse tasks or `pr00fview --agents task add <title> --batch <name>`, including subagent \
    work. Link with `spawn --task <number>`. The orchestrator marks verified tasks done.";

/// What a worker is told besides its task.
pub(super) fn brief(task: &str, branch: &str, instructions: Option<&str>) -> String {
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
pub(super) fn for_orchestrator(
    planning: bool,
    workers: usize,
    instructions: Option<&str>,
) -> Option<String> {
    let instructions = instructions.filter(|_| !planning && workers == 0)?;
    Some(format!(
        "## From the user, for the orchestrator\n\n{instructions}"
    ))
}

/// [`for_orchestrator`] for whoever asks from `env`, before its worker is opened.
pub(super) fn orchestrator_words(env: &verify_core::terminal::Env) -> Option<String> {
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
pub(super) fn open_task(id: u64) -> Result<PathBuf, i32> {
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
pub(super) fn link_task(project: &Path, id: u64, branch: &str) {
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
pub(super) fn early_reminder(id: u64, batch: &str, left: &[u64]) -> String {
    let left = numbers(left.iter().copied());
    format!(
        "Reminder: task {id} is in a later batch, and batch {batch} is not done yet (tasks \
         {left}). Finish and verify those first, or mark them done if they are."
    )
}

/// Creates the worktree of `branch` and opens a worker in it on the task of `saved`. Gives
/// the branch it is on, or the exit code once it said why there is none.
pub(super) fn open(
    env: &verify_core::terminal::Env,
    branch: &str,
    saved: &Path,
) -> Result<String, i32> {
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
pub(super) fn recovery(folder: &str, branch: &str) -> String {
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
pub(super) fn recovery(folder: &str, branch: &str) -> String {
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

pub(super) fn not_created(error: &CreateError) -> i32 {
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
pub(super) fn here() -> io::Result<Place> {
    let folder = std::env::current_dir()?;
    Ok(place(&folder, &trees(&folder)?))
}

/// The worktrees of the repository of `folder`; none outside Git.
pub(super) fn trees(folder: &Path) -> io::Result<Vec<Tree>> {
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
pub(super) fn mark_reported() -> io::Result<()> {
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

/// The folder of the worker named by `target`: that of the branch of that name in the
/// repository it is called from, else `target` as a folder.
pub(super) fn worker_folder(target: &str) -> io::Result<PathBuf> {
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
