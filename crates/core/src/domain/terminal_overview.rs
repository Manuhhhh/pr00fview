//! The terminals of every project at once: where each one belongs, how the workers of an
//! orchestrator are and which terminals can go.
use super::agent::Activity;
use super::terminal::{TabState, nest};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// A working folder of a repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tree {
    pub folder: PathBuf,
    /// `None` on a detached HEAD.
    pub branch: Option<String>,
    /// The one the repository was made with.
    pub main: bool,
}

/// The project and the working folder a terminal belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub project: PathBuf,
    pub worktree: PathBuf,
    pub branch: Option<String>,
}

/// A working folder with its terminals.
#[derive(Debug, PartialEq, Eq)]
pub struct WorktreeGroup {
    pub folder: PathBuf,
    pub branch: Option<String>,
    pub sessions: Vec<u64>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ProjectGroup {
    pub folder: PathBuf,
    pub worktrees: Vec<WorktreeGroup>,
}

/// Where a terminal opened in `cwd` belongs, among the working folders of its repository.
/// Without any, the folder is a project of its own.
pub fn place(cwd: &Path, trees: &[Tree]) -> Place {
    // The deepest one: a worktree may lie inside another.
    let tree = trees
        .iter()
        .filter(|t| cwd.starts_with(&t.folder))
        .max_by_key(|t| t.folder.components().count());
    let Some(tree) = tree else {
        return Place {
            project: cwd.to_path_buf(),
            worktree: cwd.to_path_buf(),
            branch: None,
        };
    };
    let main = trees.iter().find(|t| t.main).unwrap_or(tree);
    Place {
        project: main.folder.clone(),
        worktree: tree.folder.clone(),
        branch: tree.branch.clone(),
    }
}

/// Projects and working folders in the order of their first terminal.
pub fn group(placed: impl IntoIterator<Item = (u64, Place)>) -> Vec<ProjectGroup> {
    let mut projects: Vec<ProjectGroup> = Vec::new();
    for (session, place) in placed {
        let found = projects.iter().position(|p| p.folder == place.project);
        let at = found.unwrap_or_else(|| {
            projects.push(ProjectGroup {
                folder: place.project,
                worktrees: Vec::new(),
            });
            projects.len() - 1
        });
        let worktrees = &mut projects[at].worktrees;
        match worktrees.iter_mut().find(|w| w.folder == place.worktree) {
            Some(worktree) => worktree.sessions.push(session),
            None => worktrees.push(WorktreeGroup {
                folder: place.worktree,
                branch: place.branch,
                sessions: vec![session],
            }),
        }
    }
    projects
}

/// The rows drawn under the header of a working folder: the session and its tree guides.
pub type FolderRows = (usize, Vec<(u64, Vec<bool>)>);

/// What goes under each working folder of `project`, by its position: its terminals, each
/// followed by its workers wherever they work. A folder left without rows is left out.
pub fn arrange(project: &ProjectGroup, parent: impl Fn(u64) -> Option<u64>) -> Vec<FolderRows> {
    let folder_of: BTreeMap<u64, usize> = project
        .worktrees
        .iter()
        .enumerate()
        .flat_map(|(at, w)| w.sessions.iter().map(move |&id| (id, at)))
        .collect();
    let rows: Vec<(u64, Option<u64>)> = project
        .worktrees
        .iter()
        .flat_map(|w| &w.sessions)
        .map(|&id| (id, parent(id)))
        .collect();
    let mut found: BTreeMap<usize, Vec<(u64, Vec<bool>)>> = BTreeMap::new();
    let mut at = 0;
    for (id, guides) in nest(&rows) {
        // A row of the top level says where those under it go.
        if guides.is_empty() {
            at = folder_of[&id];
        }
        found.entry(at).or_default().push((id, guides));
    }
    found.into_iter().collect()
}

/// How a worker is, over all its tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerState {
    NeedsYou,
    Working,
    Done,
    /// No agent, or one that said nothing.
    NoStatus,
}

/// What a tab waits from the user wins over work in progress, and that over work done.
pub fn worker_state(tabs: impl IntoIterator<Item = Option<Activity>>) -> WorkerState {
    let mut found = WorkerState::NoStatus;
    for activity in tabs.into_iter().flatten() {
        match activity {
            _ if activity.needs_attention() => return WorkerState::NeedsYou,
            Activity::Working => found = WorkerState::Working,
            _ if found == WorkerState::NoStatus => found = WorkerState::Done,
            _ => {}
        }
    }
    found
}

/// How many workers of an orchestrator are in each state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub working: usize,
    pub needs_you: usize,
    pub done: usize,
    pub no_status: usize,
}

/// The workers of each orchestrator, those of its workers too. Each terminal comes with its
/// orchestrator; one without workers has no tally.
pub fn tallies(
    terminals: impl IntoIterator<Item = (u64, Option<u64>, WorkerState)>,
) -> BTreeMap<u64, Tally> {
    let terminals: Vec<_> = terminals.into_iter().collect();
    let parents: BTreeMap<u64, u64> = terminals
        .iter()
        .filter_map(|&(id, parent, _)| Some((id, parent?)))
        .collect();
    let mut found: BTreeMap<u64, Tally> = BTreeMap::new();
    for &(id, _, state) in &terminals {
        // Once each, also where terminals spawned each other.
        let mut seen = BTreeSet::from([id]);
        let mut at = id;
        while let Some(&parent) = parents.get(&at)
            && seen.insert(parent)
        {
            let tally = found.entry(parent).or_default();
            match state {
                WorkerState::NeedsYou => tally.needs_you += 1,
                WorkerState::Working => tally.working += 1,
                WorkerState::Done => tally.done += 1,
                WorkerState::NoStatus => tally.no_status += 1,
            }
            at = parent;
        }
    }
    found
}

/// What is known about a tab when deciding whether closing it loses something.
#[derive(Clone, Copy, Debug)]
pub struct TabFacts {
    pub state: TabState,
    /// Its shell waits for a command.
    pub idle: bool,
    pub agent: bool,
}

/// Nothing runs in any tab of the terminal and no agent holds a conversation in it.
pub fn finished(tabs: impl IntoIterator<Item = TabFacts>) -> bool {
    let mut tabs = tabs.into_iter().peekable();
    // An interrupted one stays: the user may want to start it again.
    tabs.peek().is_some()
        && tabs.all(|tab| {
            !tab.agent
                && match tab.state {
                    TabState::Ended(_) => true,
                    TabState::Live => tab.idle,
                    TabState::Starting | TabState::Interrupted => false,
                }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(folder: &str, branch: &str, main: bool) -> Tree {
        Tree {
            folder: folder.into(),
            branch: Some(branch.into()),
            main,
        }
    }

    #[test]
    fn a_folder_belongs_to_the_closest_worktree_of_the_project_of_the_main_one() {
        let trees = [
            tree("/w/app", "main", true),
            tree("/w/app/in/feat", "feat", false),
        ];
        let at = place(Path::new("/w/app/in/feat/src"), &trees);
        assert_eq!(at.project, Path::new("/w/app"));
        assert_eq!(at.worktree, Path::new("/w/app/in/feat"));
        assert_eq!(at.branch.as_deref(), Some("feat"));
    }

    #[test]
    fn a_folder_outside_every_worktree_is_its_own_project() {
        let at = place(Path::new("/w/notes"), &[]);
        assert_eq!(at.project, Path::new("/w/notes"));
        assert_eq!(at.worktree, Path::new("/w/notes"));
        assert_eq!(at.branch, None);
    }

    #[test]
    fn terminals_are_grouped_by_project_then_worktree_in_order_of_appearance() {
        let trees = [tree("/w/app", "main", true), tree("/w/feat", "feat", false)];
        let at = |id, folder: &str, trees: &[Tree]| (id, place(Path::new(folder), trees));
        let found = group([
            at(1, "/w/feat", &trees),
            at(2, "/w/other", &[]),
            at(3, "/w/app", &trees),
            at(4, "/w/feat/src", &trees),
        ]);
        let shape: Vec<_> = found
            .iter()
            .map(|p| {
                let trees = p.worktrees.iter();
                let trees: Vec<_> = trees
                    .map(|w| (w.folder.clone(), w.sessions.clone()))
                    .collect();
                (p.folder.clone(), trees)
            })
            .collect();
        let path = PathBuf::from;
        assert_eq!(
            shape,
            [
                (
                    path("/w/app"),
                    vec![(path("/w/feat"), vec![1, 4]), (path("/w/app"), vec![3])]
                ),
                (path("/w/other"), vec![(path("/w/other"), vec![2])]),
            ]
        );
    }

    #[test]
    fn a_worker_leaves_its_working_folder_to_follow_its_orchestrator() {
        let tree = |folder: &str, sessions: &[u64]| WorktreeGroup {
            folder: folder.into(),
            branch: None,
            sessions: sessions.to_vec(),
        };
        let project = ProjectGroup {
            folder: "/w/app".into(),
            worktrees: vec![
                tree("/w/app", &[1, 2]),
                tree("/w/one", &[3]),
                tree("/w/two", &[4, 5]),
            ],
        };
        // 3 and 4 are workers of 1; 5 was spawned by a terminal of another project.
        let found = arrange(&project, |id| match id {
            3 | 4 => Some(1),
            5 => Some(9),
            _ => None,
        });
        assert_eq!(
            found,
            [
                (
                    0,
                    vec![(1, vec![]), (3, vec![true]), (4, vec![false]), (2, vec![])]
                ),
                (2, vec![(5, vec![])]),
            ]
        );
    }

    #[test]
    fn only_ended_tabs_and_idle_shells_without_an_agent_are_finished() {
        let tab = |state, idle, agent| TabFacts { state, idle, agent };
        let ended = tab(TabState::Ended(Some(0)), false, false);
        let idle = tab(TabState::Live, true, false);
        assert!(finished([ended, idle]));
        assert!(!finished([ended, tab(TabState::Live, false, false)]));
        assert!(!finished([tab(TabState::Live, true, true)]));
        assert!(!finished([tab(TabState::Starting, false, false)]));
        assert!(!finished([tab(TabState::Interrupted, false, false)]));
        assert!(!finished([]));
    }

    #[test]
    fn a_worker_is_what_its_most_pressing_tab_says() {
        use Activity::{AwaitingReply, Done, Error, Working};
        let of = |tabs: &[Option<Activity>]| worker_state(tabs.iter().copied());
        assert_eq!(
            of(&[Some(Working), Some(AwaitingReply)]),
            WorkerState::NeedsYou
        );
        assert_eq!(of(&[Some(Done), Some(Error)]), WorkerState::NeedsYou);
        assert_eq!(of(&[Some(Done), Some(Working)]), WorkerState::Working);
        assert_eq!(of(&[None, Some(Done)]), WorkerState::Done);
        assert_eq!(of(&[None]), WorkerState::NoStatus);
        assert_eq!(of(&[]), WorkerState::NoStatus);
    }

    #[test]
    fn an_orchestrator_counts_every_worker_below_it() {
        use WorkerState::{Done, NeedsYou, NoStatus, Working};
        let found = tallies([
            (1, None, NoStatus),
            (2, Some(1), Working),
            (3, Some(1), Done),
            (4, Some(2), NeedsYou),
            (5, Some(1), NoStatus),
            (6, None, Working),
        ]);
        let tally = |working, needs_you, done, no_status| Tally {
            working,
            needs_you,
            done,
            no_status,
        };
        assert_eq!(
            found,
            BTreeMap::from([(1, tally(1, 1, 1, 1)), (2, tally(0, 1, 0, 0))])
        );
    }

    #[test]
    fn terminals_that_spawned_each_other_do_not_count_themselves() {
        let found = tallies([
            (1, Some(2), WorkerState::Done),
            (2, Some(1), WorkerState::Done),
        ]);
        let other = Tally {
            done: 1,
            ..Tally::default()
        };
        assert_eq!(found, BTreeMap::from([(1, other), (2, other)]));
    }
}
