//! `pr00fview --agents task`: the task list of a project.
use super::{here, resolved, trees, warn_leftover_worktrees};
use crate::cli::TaskView;
use pr00fview_core::domain::{
    agent::Activity,
    task_list::{TaskList, TaskState},
    terminal_overview::{WorkerState as WorkerAt, place, worker_state},
};
use std::{collections::HashMap, fmt::Write, io};
use verify_core::{
    task_list,
    terminal::agents::{self, WorkerState},
};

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
pub(super) const MAX_TASKS: usize = 100;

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
pub(super) fn branch_workers() -> Option<(HashMap<String, WorkerAt>, bool)> {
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

pub(super) fn task_lines(
    list: &TaskList,
    workers: &HashMap<String, WorkerAt>,
    view: &TaskView,
) -> String {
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

pub(super) fn numbers(ids: impl Iterator<Item = u64>) -> String {
    let ids: Vec<String> = ids.map(|id| id.to_string()).collect();
    ids.join(", ")
}

pub(super) fn unusable_list(error: &io::Error) -> i32 {
    eprintln!("pr00fview: the task list could not be used: {error}");
    1
}
