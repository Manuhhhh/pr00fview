//! The task list of each project, a private file of the user's state folder: nothing is read
//! from the repository, and no text in it is ever run.
use crate::{per_folder::PerFolder, platform};
use pr00fview_core::domain::task_list::{Task, TaskList};
use serde_json::{Value, json};
use std::{fs::File, io, path::Path};

fn store() -> PerFolder {
    PerFolder::for_user("task-lists")
}

/// The tasks of the project whose main folder is `project`.
pub fn load(project: &Path) -> io::Result<TaskList> {
    load_in(&store(), project)
}

/// Changes the list of `project` with no other process writing it meanwhile.
pub fn change<T>(project: &Path, change: impl FnOnce(&mut TaskList) -> T) -> io::Result<T> {
    change_in(&store(), project, change)
}

fn load_in(store: &PerFolder, project: &Path) -> io::Result<TaskList> {
    let tasks = store.load(project, "tasks", decode)?;
    Ok(TaskList { tasks })
}

fn change_in<T>(
    store: &PerFolder,
    project: &Path,
    change: impl FnOnce(&mut TaskList) -> T,
) -> io::Result<T> {
    let lock = store.file(project)?.with_extension("lock");
    if let Some(folder) = lock.parent() {
        platform::create_user_dirs(folder)?;
    }
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock)?;
    // Released when the file is dropped.
    lock.lock()?;
    let mut list = load_in(store, project)?;
    let done = change(&mut list);
    store.save(project, Some(&encode(&list)))?;
    Ok(done)
}

fn encode(list: &TaskList) -> Vec<u8> {
    let tasks: Vec<Value> = list
        .tasks
        .iter()
        .map(|t| {
            json!({
                "id": t.id, "title": t.title, "batch": t.batch, "branch": t.branch,
                "reported": t.reported, "done": t.done,
            })
        })
        .collect();
    json!({"version": 1, "tasks": tasks})
        .to_string()
        .into_bytes()
}

fn decode(bytes: &[u8]) -> Option<Vec<Task>> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    if value["version"] != 1 {
        return None;
    }
    let tasks = value["tasks"].as_array()?.iter();
    tasks
        .map(|t| {
            Some(Task {
                id: t["id"].as_u64()?,
                title: t["title"].as_str()?.into(),
                batch: t["batch"].as_str()?.into(),
                branch: t["branch"].as_str().map(str::to_owned),
                reported: t["reported"].as_bool()?,
                done: t["done"].as_bool()?,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_changed_is_read_back_for_that_project_only() {
        let folder = tempfile::tempdir().unwrap();
        let store = PerFolder::in_folder(folder.path());
        let project = Path::new("/w/api");
        let id = change_in(&store, project, |list| {
            list.add("Fix it", Some("first"), Some("feat/x"));
            list.add("Other", None, None)
        })
        .unwrap();
        change_in(&store, project, |list| {
            list.report("feat/x");
            list.finish(id.unwrap());
        })
        .unwrap();
        let list = load_in(&store, project).unwrap();
        let task = |id, title: &str, branch: Option<&str>, reported, done| Task {
            id,
            title: title.into(),
            batch: "first".into(),
            branch: branch.map(str::to_owned),
            reported,
            done,
        };
        assert_eq!(
            list.tasks,
            [
                task(1, "Fix it", Some("feat/x"), true, false),
                task(2, "Other", None, false, true)
            ]
        );
        assert_eq!(
            load_in(&store, Path::new("/w/web")).unwrap(),
            TaskList::default()
        );
    }

    #[test]
    fn processes_writing_at_once_lose_no_task() {
        let folder = tempfile::tempdir().unwrap();
        let project = Path::new("/w/api");
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    let store = PerFolder::in_folder(folder.path());
                    change_in(&store, project, |list| list.add("a", None, None)).unwrap();
                });
            }
        });
        let store = PerFolder::in_folder(folder.path());
        let list = load_in(&store, project).unwrap();
        let ids: Vec<u64> = list.tasks.iter().map(|t| t.id).collect();
        assert_eq!(ids, (1..=8).collect::<Vec<_>>());
    }
}
