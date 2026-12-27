//! The tasks of a project, grouped in batches, and where each one stands. Pure rules.
use super::{agent::clean, terminal_overview::WorkerState};

/// Longer titles are cut, in characters.
pub const MAX_TITLE: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    pub id: u64,
    pub title: String,
    pub batch: String,
    /// The branch its worker works on; without one, no worker speaks for it.
    pub branch: Option<String>,
    /// Its worker reported.
    pub reported: bool,
    pub done: bool,
    /// The tasks that must be done before this one starts.
    pub after: Vec<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskState {
    Pending,
    InProgress,
    NeedsYou,
    Reported,
    Done,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Batch<'a> {
    pub name: &'a str,
    pub tasks: Vec<&'a Task>,
    pub finished: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskList {
    pub tasks: Vec<Task>,
}

impl Task {
    /// `worker` is how the terminals of its branch are; `None` without any.
    pub fn state(&self, worker: Option<WorkerState>) -> TaskState {
        match worker {
            _ if self.done => TaskState::Done,
            Some(WorkerState::NeedsYou) => TaskState::NeedsYou,
            Some(WorkerState::Working) => TaskState::InProgress,
            _ if self.reported => TaskState::Reported,
            Some(WorkerState::Done | WorkerState::NoStatus) => TaskState::InProgress,
            None => TaskState::Pending,
        }
    }
}

impl TaskList {
    /// The new task's number. `None` for a title or a batch with nothing to show. Without a
    /// batch it joins the current one; when all are finished it opens the next number.
    pub fn add(&mut self, title: &str, batch: Option<&str>, branch: Option<&str>) -> Option<u64> {
        let title = line(title)?;
        let batch = match batch {
            Some(batch) => line(batch)?,
            None => self.open_batch(),
        };
        let id = self
            .tasks
            .iter()
            .map(|t| t.id)
            .max()
            .unwrap_or(0)
            .checked_add(1)?;
        self.tasks.push(Task {
            id,
            title,
            batch,
            branch: branch.map(str::to_owned),
            reported: false,
            done: false,
            after: Vec::new(),
        });
        Some(id)
    }

    /// Like [`add`](Self::add), for a task that waits for those of `after`. `Err` with the
    /// first number that is no task of the list, adding nothing.
    pub fn add_after(
        &mut self,
        title: &str,
        batch: Option<&str>,
        branch: Option<&str>,
        after: &[u64],
    ) -> Result<Option<u64>, u64> {
        let unknown = after
            .iter()
            .find(|id| !self.tasks.iter().any(|t| t.id == **id));
        if let Some(id) = unknown {
            return Err(*id);
        }
        let added = self.add(title, batch, branch);
        if let Some(task) = self.tasks.last_mut().filter(|_| added.is_some()) {
            task.after = after.to_vec();
            task.after.sort_unstable();
            task.after.dedup();
        }
        Ok(added)
    }

    /// The tasks `id` comes after that are not done yet.
    pub fn waiting_for(&self, id: u64) -> Vec<&Task> {
        let Some(task) = self.tasks.iter().find(|t| t.id == id) else {
            return Vec::new();
        };
        let left = self.tasks.iter().filter(|t| !t.done);
        left.filter(|t| task.after.contains(&t.id)).collect()
    }

    fn open_batch(&self) -> String {
        let batches = self.batches();
        if let Some(current) = batches.first().filter(|b| !b.finished) {
            return current.name.to_owned();
        }
        let numbers = batches.iter().filter_map(|b| b.name.parse::<u64>().ok());
        numbers.max().unwrap_or(0).saturating_add(1).to_string()
    }

    /// The numbers of the tasks that were waiting for `id` alone and can start now; none when
    /// it was done already. `None` when there is no such task.
    pub fn finish(&mut self, id: u64) -> Option<Vec<u64>> {
        let task = self.tasks.iter_mut().find(|t| t.id == id)?;
        if std::mem::replace(&mut task.done, true) {
            return Some(Vec::new());
        }
        let freed = self
            .tasks
            .iter()
            .filter(|t| !t.done && t.after.contains(&id) && self.waiting_for(t.id).is_empty());
        Some(freed.map(|t| t.id).collect())
    }

    /// A worker on `branch` takes task `id`. False when there is no such task left to do.
    pub fn link(&mut self, id: u64, branch: &str) -> bool {
        let found = self.tasks.iter_mut().find(|t| t.id == id && !t.done);
        found
            .map(|task| {
                task.branch = Some(branch.to_owned());
                task.reported = false;
            })
            .is_some()
    }

    /// The oldest batch made before the one of task `id` that still has something left, and
    /// the numbers of those tasks: work on `id` started before them.
    pub fn left_before(&self, id: u64) -> Option<(&str, Vec<u64>)> {
        let later = &self.tasks.iter().find(|t| t.id == id)?.batch;
        // Batches are as old as their first task.
        let earlier = self.tasks.iter().take_while(|t| &t.batch != later);
        let batch = &earlier.into_iter().find(|t| {
            let same = self.tasks.iter().filter(|other| other.batch == t.batch);
            same.into_iter().any(|other| !other.done)
        })?;
        let name = batch.batch.as_str();
        let left = self.tasks.iter().filter(|t| t.batch == name && !t.done);
        Some((name, left.map(|t| t.id).collect()))
    }

    /// The worker of `branch` reported. True when a task changed.
    pub fn report(&mut self, branch: &str) -> bool {
        let mut changed = false;
        for task in &mut self.tasks {
            if !task.done && !task.reported && task.branch.as_deref() == Some(branch) {
                task.reported = true;
                changed = true;
            }
        }
        changed
    }

    /// Newest first, matching every word across number, title, batch and branch, ignoring case.
    pub fn history(&self, query: &str) -> Vec<&Task> {
        let tasks = self.tasks.iter().rev();
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return tasks.collect();
        }
        let found = tasks.filter(|task| {
            let branch = task.branch.as_deref().unwrap_or_default();
            let text = format!("#{}\n{}\n{}\n{branch}", task.id, task.title, task.batch);
            let text = text.to_lowercase();
            query.split_whitespace().all(|word| text.contains(word))
        });
        found.collect()
    }

    /// The current batch first: the oldest with something left, then the others waiting in
    /// their order, then the finished ones, the latest first.
    pub fn batches(&self) -> Vec<Batch<'_>> {
        let mut found: Vec<Batch<'_>> = Vec::new();
        for task in &self.tasks {
            let at = found.iter().position(|b| b.name == task.batch);
            let at = at.unwrap_or_else(|| {
                found.push(Batch {
                    name: &task.batch,
                    tasks: Vec::new(),
                    finished: true,
                });
                found.len() - 1
            });
            found[at].tasks.push(task);
            found[at].finished &= task.done;
        }
        let (mut finished, mut waiting): (Vec<_>, Vec<_>) =
            found.into_iter().partition(|b| b.finished);
        finished.reverse();
        waiting.append(&mut finished);
        waiting
    }
}

/// `text` as one line that can be shown, cut at [`MAX_TITLE`].
fn line(text: &str) -> Option<String> {
    let words: Vec<String> = clean(text).split_whitespace().map(str::to_owned).collect();
    let line: String = words.join(" ").chars().take(MAX_TITLE).collect();
    (!line.is_empty()).then_some(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: &[(&str, &str)]) -> TaskList {
        let mut list = TaskList::default();
        for (title, batch) in items {
            list.add(title, Some(batch), None);
        }
        list
    }

    fn order(list: &TaskList) -> Vec<(&str, bool)> {
        let all = list.batches().into_iter();
        all.map(|b| (b.name, b.finished)).collect()
    }

    #[test]
    fn a_task_is_numbered_and_its_text_is_one_clean_line() {
        let mut list = TaskList::default();
        assert_eq!(list.add(" Fix\n\u{1b}it ", None, Some("feat/x")), Some(1));
        assert_eq!(list.add(&"é".repeat(MAX_TITLE + 1), None, None), Some(2));
        assert_eq!(list.tasks[0].title, "Fix it");
        assert_eq!(list.tasks[0].branch.as_deref(), Some("feat/x"));
        assert_eq!(list.tasks[1].title.chars().count(), MAX_TITLE);
        assert_eq!(list.add(" \n", None, None), None);
        assert_eq!(list.add("x", Some(" "), None), None);
        assert_eq!(list.tasks.len(), 2);
    }

    #[test]
    fn a_task_is_linked_to_the_branch_of_its_worker_and_waits_for_a_new_report() {
        let mut list = TaskList::default();
        list.add("a", None, Some("feat/old"));
        assert!(list.report("feat/old"));
        assert!(list.link(1, "feat/new"));
        assert_eq!(list.tasks[0].branch.as_deref(), Some("feat/new"));
        assert!(!list.tasks[0].reported);
        assert!(!list.link(2, "feat/new"));
        assert!(list.finish(1).is_some());
        assert!(!list.link(1, "feat/other"), "a finished task has no worker");
    }

    #[test]
    fn without_a_batch_a_task_joins_the_current_one_or_opens_the_next_number() {
        let mut list = TaskList::default();
        list.add("a", None, None);
        list.add("b", Some("later"), None);
        list.add("c", None, None);
        assert_eq!(list.tasks[2].batch, "1");
        for id in 1..=3 {
            assert!(list.finish(id).is_some());
        }
        list.add("d", None, None);
        assert_eq!(list.tasks[3].batch, "2");
        assert!(list.finish(9).is_none());
    }

    #[test]
    fn the_current_batch_comes_first_and_the_finished_ones_last() {
        let mut list = list(&[("a", "one"), ("b", "two"), ("c", "three"), ("d", "four")]);
        list.finish(1);
        list.finish(2);
        assert_eq!(
            order(&list),
            [
                ("three", false),
                ("four", false),
                ("two", true),
                ("one", true)
            ]
        );
    }

    #[test]
    fn a_task_waits_until_every_one_it_comes_after_is_done() {
        let mut list = list(&[("a", "one"), ("b", "one")]);
        assert_eq!(list.add_after("c", None, None, &[2, 1, 2]), Ok(Some(3)));
        assert_eq!(list.add_after("d", None, None, &[3]), Ok(Some(4)));
        assert_eq!(list.add_after("e", None, None, &[1, 5]), Err(5));
        assert_eq!(list.add_after(" ", None, None, &[1]), Ok(None));
        assert_eq!(list.tasks.len(), 4);
        assert_eq!(list.tasks[2].after, [1, 2]);
        let waiting = |list: &TaskList, id| -> Vec<u64> {
            list.waiting_for(id).iter().map(|t| t.id).collect()
        };
        assert_eq!(waiting(&list, 3), [1, 2]);
        assert_eq!(list.finish(1), Some(vec![]));
        assert_eq!(waiting(&list, 3), [2]);
        assert_eq!(list.finish(2), Some(vec![3]));
        assert_eq!(list.finish(2), Some(vec![]), "it freed them already");
        assert!(waiting(&list, 3).is_empty());
        assert_eq!(waiting(&list, 4), [3]);
    }

    #[test]
    fn a_report_marks_the_unfinished_tasks_of_its_branch() {
        let mut list = TaskList::default();
        list.add("a", None, Some("x"));
        list.add("b", None, Some("y"));
        list.add("c", None, Some("x"));
        list.finish(3);
        assert!(list.report("x"));
        let reported: Vec<bool> = list.tasks.iter().map(|t| t.reported).collect();
        assert_eq!(reported, [true, false, false]);
        assert!(!list.report("z"));
    }

    #[test]
    fn work_on_a_later_batch_names_what_an_earlier_one_left() {
        let mut list = list(&[("a", "one"), ("b", "one"), ("c", "two"), ("d", "three")]);
        assert_eq!(list.left_before(1), None);
        assert_eq!(list.left_before(3), Some(("one", vec![1, 2])));
        list.finish(1);
        assert_eq!(list.left_before(4), Some(("one", vec![2])));
        list.finish(2);
        assert_eq!(list.left_before(4), Some(("two", vec![3])));
        list.finish(3);
        assert_eq!(list.left_before(4), None);
        assert_eq!(list.left_before(9), None);
    }

    #[test]
    fn a_state_comes_from_the_worker_until_the_task_is_done() {
        use TaskState as S;
        use WorkerState as W;
        let mut task = Task {
            id: 1,
            title: "a".into(),
            batch: "1".into(),
            branch: None,
            reported: false,
            done: false,
            after: Vec::new(),
        };
        let states = |task: &Task| {
            [
                None,
                Some(W::NeedsYou),
                Some(W::Working),
                Some(W::Done),
                Some(W::NoStatus),
            ]
            .map(|w| task.state(w))
        };
        assert_eq!(
            states(&task),
            [
                S::Pending,
                S::NeedsYou,
                S::InProgress,
                S::InProgress,
                S::InProgress
            ]
        );
        task.reported = true;
        assert_eq!(
            states(&task),
            [
                S::Reported,
                S::NeedsYou,
                S::InProgress,
                S::Reported,
                S::Reported
            ]
        );
        task.done = true;
        assert_eq!(states(&task), [S::Done; 5]);
    }

    #[test]
    fn the_largest_numbers_do_not_overflow() {
        let mut list = TaskList::default();
        list.add("a", Some(&u64::MAX.to_string()), None);
        assert!(list.finish(1).is_some());
        assert_eq!(list.add("b", None, None), Some(2));
        list.tasks[1].id = u64::MAX;
        assert_eq!(list.add("c", None, None), None);
    }

    #[test]
    fn the_history_has_every_task_the_latest_first_and_is_searched_by_words() {
        let mut list = TaskList::default();
        list.add("Fix the parser", Some("Chat"), Some("feat/parse"));
        list.add("Media viewer", Some("Media"), None);
        list.add("Parser docs", Some("Media"), None);
        list.finish(1);
        let found =
            |query: &str| -> Vec<u64> { list.history(query).iter().map(|t| t.id).collect() };
        assert_eq!(found(""), [3, 2, 1]);
        assert_eq!(found("PARSER"), [3, 1]);
        assert_eq!(found("parser media"), [3]);
        assert_eq!(found("feat/parse"), [1]);
        assert_eq!(found("#2"), [2]);
        assert!(found("absent").is_empty());
    }
}
