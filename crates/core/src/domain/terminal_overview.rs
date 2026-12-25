//! The terminals of every project at once: where each one belongs and which ones can go.
use super::terminal::TabState;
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
}
