//! The worktrees of a repository: creating one with its branch and a terminal in it, going to
//! one and removing it without losing work.
use super::ai::Starter;
use super::navigation::git_error;
use super::*;
use pr00fview_core::{
    domain::agent::AiFeature,
    ports::worktree::{CreateError, Left, Loss, Plan, RemoveError, Worktree},
};
use std::{
    collections::{HashMap, HashSet},
    sync::mpsc,
    time::Duration,
};

/// Nobody is typing any more.
const TYPING: Duration = Duration::from_millis(150);
/// How long the service has to say that the programs of the closed terminals ended, longer
/// than it gives them before it kills them.
const ENDING: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 8 });

#[derive(Default)]
pub(super) struct Worktrees {
    pub(super) open: Option<Sheet>,
    /// Sheets opened so far: what an earlier one asked to look at is dropped.
    sheets: u64,
    /// What a creation left when its sheet was closed already, and why it failed: the next
    /// sheet of that folder offers to remove it.
    unseen: Option<(PathBuf, String, Left)>,
    /// Closed tabs of each folder whose programs are not known to have ended. They keep
    /// the folder through every try to remove it.
    unconfirmed: HashMap<PathBuf, Unconfirmed>,
}

#[derive(Default)]
struct Unconfirmed {
    tabs: HashSet<u64>,
    /// The removal under way, until it gives up.
    waiting: Option<mpsc::Sender<()>>,
}

impl Worktrees {
    /// The service said that nothing of `tab` runs anymore.
    pub(super) fn tab_closed(&mut self, tab: u64) {
        self.unconfirmed.retain(|_, folder| {
            folder.tabs.remove(&tab);
            let remain = !folder.tabs.is_empty();
            if !remain && let Some(waiting) = folder.waiting.take() {
                // Nobody listens once the removal gave up.
                let _ = waiting.send(());
            }
            remain
        });
    }
}

/// One worktree of the list.
pub(super) struct Row {
    pub(super) tree: Worktree,
    /// Changed files; `None` until they are counted.
    pub(super) changed: Option<Result<usize, String>>,
}

pub(super) struct Removal {
    pub(super) tree: Worktree,
    pub(super) loss: Loss,
}

pub(super) struct Sheet {
    number: u64,
    /// The folder whose repository it is about.
    pub(super) base: PathBuf,
    /// `None` until read.
    pub(super) rows: Option<Result<Vec<Row>, String>>,
    pub(super) starts: Vec<String>,
    /// Full name of the branch to start from; the current commit when `None`.
    pub(super) start: Option<String>,
    pub(super) choosing: bool,
    pub(super) agent: Option<Starter>,
    /// Ignored files, and whether each one is to be copied.
    pub(super) private: Vec<(PathBuf, bool)>,
    pub(super) plan: Option<Result<Plan, String>>,
    plans: u64,
    /// Something is being created or removed.
    pub(super) busy: bool,
    pub(super) error: Option<String>,
    pub(super) left: Option<Left>,
    pub(super) removing: Option<Removal>,
    back: Option<gpui::FocusHandle>,
}

fn why_not_created(error: CreateError) -> (String, Option<Left>) {
    let said = match error {
        CreateError::BranchTaken(name) => {
            localize!(
                "La rama {name} ya existe",
                "The branch {name} already exists"
            )
        }
        CreateError::FolderTaken(folder) => localize!(
            "La carpeta {} ya existe",
            "The folder {} already exists",
            folder.display()
        ),
        CreateError::NoStart => tr(
            "No hay un commit desde el que empezar",
            "There is no commit to start from",
        )
        .into(),
        CreateError::Git(said) => said,
        CreateError::Halfway { reason, left } => return (reason, Some(left)),
    };
    (said, None)
}

fn why_not_removed(error: RemoveError) -> String {
    match error {
        RemoveError::Unknown => tr("Git ya no la conoce", "Git no longer knows it").into(),
        RemoveError::Main => tr(
            "Es la carpeta principal del repositorio",
            "It is the main folder of the repository",
        )
        .into(),
        RemoveError::Locked => tr("Está bloqueada en Git", "It is locked in Git").into(),
        RemoveError::Open => tr(
            "Es la carpeta abierta en esta ventana",
            "It is the folder open in this window",
        )
        .into(),
        RemoveError::Holds(other) => localize!(
            "No se quita: dentro está el worktree {}. Quitá ese primero",
            "Not removed: the worktree {} is inside it. Remove that one first",
            other.display()
        ),
        RemoveError::Missing => tr(
            "Su carpeta ya no está; `git worktree prune` la quita de la lista",
            "Its folder is gone; `git worktree prune` takes it off the list",
        )
        .into(),
        RemoveError::Unfinished => tr(
            "Tiene un merge, rebase o cherry-pick sin terminar",
            "A merge, rebase or cherry-pick is not finished in it",
        )
        .into(),
        RemoveError::Modified(files) => localize!(
            "No se quita: tiene cambios sin commitear en {}",
            "Not removed: it has uncommitted changes in {}",
            some_of(files.iter().map(|f| f.display().to_string()))
        ),
        RemoveError::Unreachable(commits) => localize!(
            "No se quita: ninguna rama guarda {}. Creá una rama ahí primero",
            "Not removed: no branch keeps {}. Create a branch there first",
            some_of(commits.into_iter())
        ),
        RemoveError::Changed => tr(
            "Cambió desde que se miró; revisala de nuevo",
            "It changed since it was looked at; review it again",
        )
        .into(),
        RemoveError::Git(said) => said,
    }
}

/// The first ones by name, and how many more there are.
pub(super) fn some_of(names: impl ExactSizeIterator<Item = String>) -> String {
    const SHOWN: usize = 6;
    let more = names.len().saturating_sub(SHOWN);
    let shown = names.take(SHOWN).collect::<Vec<_>>().join(", ");
    match more {
        0 => shown,
        _ => localize!("{shown} y {more} más", "{shown} and {more} more"),
    }
}

/// What a creation that failed halfway left.
pub(super) fn left_behind(left: &Left) -> String {
    let folder = left.folder.iter().map(|f| f.display().to_string());
    let branch = left.branch.iter();
    let branch = branch.map(|b| localize!("la rama {b}", "the branch {b}"));
    let what = folder.chain(branch).collect::<Vec<_>>().join(", ");
    localize!("Quedó creado: {what}", "Left behind: {what}")
}

/// A branch as it is written by hand.
pub(super) fn short(name: &str) -> &str {
    name.strip_prefix("refs/heads/")
        .or_else(|| name.strip_prefix("refs/remotes/"))
        .unwrap_or(name)
}

impl ReviewView {
    /// The folder on screen: that of the terminal, else the open one.
    pub(super) fn worktrees_base(&self) -> Option<PathBuf> {
        let terminals = &self.terminals;
        let selected = terminals.selected.and_then(|id| terminals.sessions.get(id));
        let there = selected.map(|s| s.cwd.clone());
        match terminals.shown {
            true => there.or_else(|| self.root.clone()),
            false => self.root.clone().or(there),
        }
    }

    pub(super) fn open_worktrees(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(base) = self.worktrees_base() else {
            self.notice = Some(tr("Abrí un proyecto primero", "Open a project first").into());
            cx.notify();
            return;
        };
        let back = window.focused(cx);
        self.take_keys(window, cx);
        for field in [Field::Worktree, Field::WorktreeStart] {
            self.nav.clear(field, cx);
        }
        self.worktrees.sheets += 1;
        let unseen = self.worktrees.unseen.take_if(|(from, ..)| *from == base);
        let (error, left) = unseen.map(|(_, why, left)| (why, left)).unzip();
        self.worktrees.open = Some(Sheet {
            number: self.worktrees.sheets,
            base,
            rows: None,
            starts: Vec::new(),
            start: None,
            choosing: false,
            agent: super::ai::default_agent(),
            private: Vec::new(),
            plan: None,
            plans: 0,
            busy: false,
            error,
            left,
            removing: None,
            back,
        });
        window.focus(&self.nav.field(Field::Worktree).focus_handle(cx), cx);
        self.read_worktrees(cx);
        cx.notify();
    }

    pub(super) fn close_worktrees(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(sheet) = self.worktrees.open.take() {
            // The terminal it was opened from may have been closed with its worktree.
            let gone = |back: &gpui::FocusHandle| {
                *back == self.terminals.focus && !self.terminals.visible()
            };
            let back = sheet.back.as_ref().filter(|back| !gone(back));
            window.focus(back.unwrap_or(&self.focus), cx);
        }
        cx.notify();
    }

    /// Runs `job` off the GPUI thread and hands its answer to the sheet that asked, while it
    /// is still the one on screen.
    fn ask_worktrees<T: Send + 'static>(
        &mut self,
        job: impl FnOnce(&Services) -> T + Send + 'static,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(number) = self.worktrees.open.as_ref().map(|s| s.number) else {
            return;
        };
        let then = |v: &mut Self, answer, here, cx: &mut Context<Self>| {
            if here {
                then(v, answer, cx);
            }
        };
        self.work_worktrees(number, job, then, cx);
    }

    /// Runs `job` off the GPUI thread. Its answer is heard also when the sheet `number`, which
    /// asked, is not the one on screen any more: `then` is told whether it is.
    fn work_worktrees<T: Send + 'static>(
        &mut self,
        number: u64,
        job: impl FnOnce(&Services) -> T + Send + 'static,
        then: impl FnOnce(&mut Self, T, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let services = self.services.clone();
        let job = cx
            .background_executor()
            .spawn(async move { job(&services) });
        cx.spawn(async move |this, cx| {
            let answer = job.await;
            this.update(cx, |v, cx| {
                let here = v.worktrees.open.as_ref().map(|s| s.number) == Some(number);
                then(v, answer, here, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Reads the list, what one can start from and the files that Git ignores.
    fn read_worktrees(&mut self, cx: &mut Context<Self>) {
        let Some(base) = self.worktrees.open.as_ref().map(|s| s.base.clone()) else {
            return;
        };
        self.ask_worktrees(
            move |services| {
                let trees = &services.worktrees;
                let list = trees.list(&base);
                // Without them there is still the current commit, and nothing to copy.
                let starts = trees.starts(&base).unwrap_or_default();
                (list, starts, trees.private_files(&base).unwrap_or_default())
            },
            |v, (list, starts, private), cx| {
                let Some(sheet) = &mut v.worktrees.open else {
                    return;
                };
                let row = |tree| Row {
                    tree,
                    changed: None,
                };
                let list = list.map_err(|e| git_error(&e));
                // A deleted folder without a branch holds nothing to act on. With one, it stays:
                // that branch is taken until Git forgets the folder.
                let shown = |tree: &Worktree| !tree.missing || tree.branch.is_some();
                sheet.rows = Some(list.map(|all| all.into_iter().filter(shown).map(row).collect()));
                sheet.starts = starts;
                let chosen = std::mem::take(&mut sheet.private);
                let kept = |file: &PathBuf| chosen.iter().any(|(f, on)| f == file && *on);
                sheet.private = private.into_iter().map(|f| (f.clone(), kept(&f))).collect();
                v.count_worktrees(cx);
            },
            cx,
        );
    }

    /// Counts the changed files of each one, one after another.
    fn count_worktrees(&mut self, cx: &mut Context<Self>) {
        let Some(Some(Ok(rows))) = self.worktrees.open.as_ref().map(|s| &s.rows) else {
            return;
        };
        let next = rows.iter().find(|r| r.changed.is_none() && !r.tree.missing);
        let Some(folder) = next.map(|r| r.tree.folder.clone()) else {
            return;
        };
        let asked = folder.clone();
        self.ask_worktrees(
            move |services| {
                // One with staged and unstaged changes counts once.
                services.git.status(&asked).map(|status| {
                    let files = status.entries.into_iter().map(|e| e.path);
                    files.collect::<std::collections::HashSet<_>>().len()
                })
            },
            move |v, count, cx| {
                if let Some(Some(Ok(rows))) = v.worktrees.open.as_mut().map(|s| &mut s.rows)
                    && let Some(row) = rows.iter_mut().find(|r| r.tree.folder == folder)
                {
                    row.changed = Some(count.map_err(|e| git_error(&e)));
                    v.count_worktrees(cx);
                }
            },
            cx,
        );
    }

    /// Looks at what the written name would create, once nobody types.
    pub(super) fn plan_worktree(&mut self, cx: &mut Context<Self>) {
        let name = self
            .nav
            .field(Field::Worktree)
            .read(cx)
            .text()
            .trim()
            .to_owned();
        let Some(sheet) = &mut self.worktrees.open else {
            return;
        };
        sheet.plans += 1;
        sheet.plan = None;
        cx.notify();
        if name.is_empty() {
            return;
        }
        let (plans, number) = (sheet.plans, sheet.number);
        let typed = cx.background_executor().timer(TYPING);
        cx.spawn(async move |this, cx| {
            typed.await;
            this.update(cx, |v, cx| {
                let current = move |v: &Self| {
                    let sheet = v.worktrees.open.as_ref();
                    sheet
                        .filter(|s| (s.number, s.plans) == (number, plans))
                        .is_some()
                };
                if !current(v) {
                    return;
                }
                let Some(sheet) = &v.worktrees.open else {
                    return;
                };
                let (base, start) = (sheet.base.clone(), sheet.start.clone());
                v.ask_worktrees(
                    move |services| services.worktrees.plan(&base, &name, start.as_deref()),
                    move |v, plan, _| {
                        if current(v)
                            && let Some(sheet) = &mut v.worktrees.open
                        {
                            sheet.plan = Some(plan.map_err(|e| why_not_created(e).0));
                        }
                    },
                    cx,
                );
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn start_worktree_at(&mut self, start: Option<String>, cx: &mut Context<Self>) {
        if let Some(sheet) = &mut self.worktrees.open {
            (sheet.start, sheet.choosing) = (start, false);
        }
        self.plan_worktree(cx);
    }

    /// Whether a hook of the repository may run: only in the open folder, once trusted.
    pub(super) fn worktree_hooks(&self, base: &Path) -> bool {
        self.folder_trusted && self.root.as_deref() == Some(base)
    }

    /// Creates what the form shows, and opens a terminal in it.
    pub(super) fn create_worktree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hooks = |v: &Self| {
            let sheet = v.worktrees.open.as_ref();
            sheet.is_some_and(|s| v.worktree_hooks(&s.base))
        };
        let hooks = hooks(self);
        let Some(sheet) = self.worktrees.open.as_mut().filter(|s| !s.busy) else {
            return;
        };
        let Some(Ok(plan)) = sheet.plan.clone() else {
            return;
        };
        (sheet.busy, sheet.error, sheet.left) = (true, None, None);
        let (number, base, agent) = (sheet.number, sheet.base.clone(), sheet.agent);
        let chosen = sheet.private.iter().filter(|(_, on)| *on);
        let files: Vec<PathBuf> = chosen.map(|(file, _)| file.clone()).collect();
        let trees = self.services.worktrees.clone();
        let job = cx.background_executor().spawn({
            let (plan, base) = (plan.clone(), base.clone());
            async move {
                let hook = trees.create(&base, &plan, hooks)?;
                let copy = |file: PathBuf| {
                    let failed = trees.copy(&base, &plan.folder, &file).err()?;
                    Some((file, failed.to_string()))
                };
                Ok((hook, files.into_iter().filter_map(copy).collect::<Vec<_>>()))
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let done = job.await;
            this.update_in(cx, |v, window, cx| {
                let here = v.worktrees.open.as_ref().map(|s| s.number) == Some(number);
                match done {
                    Ok((hook, uncopied)) => {
                        let copies = uncopied.into_iter().map(|(file, why)| {
                            let file = file.display();
                            localize!("No se copió {file}: {why}", "{file} was not copied: {why}")
                        });
                        let told: Vec<String> = hook.into_iter().chain(copies).collect();
                        if !told.is_empty() {
                            v.notice = Some(told.join(" · "));
                        }
                        // Closed meanwhile: it is in the list, and nothing moves by itself.
                        if here {
                            v.worktrees.open = None;
                            v.enter_worktree(&plan, agent, window, cx);
                        }
                    }
                    Err(e) => {
                        let (why, left) = why_not_created(e);
                        match v.worktrees.open.as_mut().filter(|_| here) {
                            Some(sheet) => {
                                (sheet.busy, sheet.error, sheet.left) = (false, Some(why), left);
                                v.read_worktrees(cx);
                            }
                            None => v.leave_unseen(base, why, left),
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// A terminal in the new folder, named after its branch, with the agent started.
    fn enter_worktree(
        &mut self,
        plan: &Plan,
        agent: Option<Starter>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Chosen before AI was switched off, it is not started either.
        let agent = agent.filter(|_| super::ai::enabled(AiFeature::Agents));
        let id = self.add_session(&plan.folder, agent, cx);
        self.terminals.sessions.rename(id, &plan.branch);
        self.terminals.diff.open = true;
        self.open_terminal(id, window, cx);
        self.start_agent(agent);
    }

    /// Tells what failed when its sheet is closed, and keeps what was left for the next one.
    fn leave_unseen(&mut self, base: PathBuf, why: String, left: Option<Left>) {
        let told = left
            .as_ref()
            .map(|left| format!("{why} · {}", left_behind(left)));
        self.notice = Some(told.unwrap_or_else(|| why.clone()));
        if let Some(left) = left {
            self.worktrees.unseen = Some((base, why, left));
        }
    }

    /// Removes what the failed attempt created.
    pub(super) fn undo_worktree(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = self.worktrees.open.as_mut().filter(|s| !s.busy) else {
            return;
        };
        let Some(left) = sheet.left.clone() else {
            return;
        };
        sheet.busy = true;
        let (number, base) = (sheet.number, sheet.base.clone());
        let (from, what) = (base.clone(), left.clone());
        self.work_worktrees(
            number,
            move |services| services.worktrees.undo(&from, &what),
            |v, done, here, cx| {
                let failed = done.err().map(why_not_removed);
                match (v.worktrees.open.as_mut().filter(|_| here), failed) {
                    (Some(sheet), None) => {
                        (sheet.busy, sheet.error, sheet.left) = (false, None, None);
                    }
                    (Some(sheet), why) => (sheet.busy, sheet.error) = (false, why),
                    (None, Some(why)) => v.leave_unseen(base, why, Some(left)),
                    (None, None) => {}
                }
                v.read_worktrees(cx);
                v.plan_worktree(cx);
            },
            cx,
        );
        cx.notify();
    }

    /// The terminal and the diff of a worktree.
    pub(super) fn visit_worktree(
        &mut self,
        tree: &Worktree,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if tree.missing {
            return;
        }
        self.worktrees.open = None;
        let all = self.terminals.sessions.all();
        let id = match all.iter().find(|s| s.cwd == tree.folder).map(|s| s.id) {
            Some(id) => id,
            None => {
                let starter = super::ai::default_agent();
                let id = self.add_session(&tree.folder, starter, cx);
                self.start_agent(starter);
                if let Some(branch) = &tree.branch {
                    self.terminals.sessions.rename(id, branch);
                }
                id
            }
        };
        self.terminals.diff.open = true;
        self.open_terminal(id, window, cx);
    }

    /// The workspaces whose folder is in `folder`.
    pub(super) fn sessions_in(&self, folder: &Path) -> Vec<(u64, String)> {
        let all = self.terminals.sessions.all().iter();
        all.filter(|s| s.cwd.starts_with(folder))
            .map(|s| (s.id, s.name.clone()))
            .collect()
    }

    /// Where Git is asked from to remove `folder`: another worktree, as Git asks.
    fn removal_from(&self, folder: &Path) -> Option<PathBuf> {
        let sheet = self.worktrees.open.as_ref()?;
        let rows = sheet.rows.as_ref().and_then(|r| r.as_ref().ok());
        let mut others = rows.into_iter().flatten().map(|r| &r.tree);
        let other = others.find(|t| t.folder != folder && !t.missing);
        Some(other.map_or_else(|| sheet.base.clone(), |t| t.folder.clone()))
    }

    /// Looks at what removing a worktree would lose, to ask about it.
    pub(super) fn ask_remove_worktree(&mut self, tree: Worktree, cx: &mut Context<Self>) {
        let Some(from) = self.removal_from(&tree.folder) else {
            return;
        };
        let Some(sheet) = self.worktrees.open.as_mut().filter(|s| !s.busy) else {
            return;
        };
        (sheet.busy, sheet.error, sheet.left, sheet.removing) = (true, None, None, None);
        let (root, folder) = (self.root.clone(), tree.folder.clone());
        self.ask_worktrees(
            move |services| {
                // The one of the window stays, whatever folder the list was opened from.
                if let Some(root) = root
                    && let Err(RemoveError::Open) = services.worktrees.loss(&root, &folder)
                {
                    return Err(RemoveError::Open);
                }
                services.worktrees.loss(&from, &folder)
            },
            move |v, loss, _| {
                let Some(sheet) = &mut v.worktrees.open else {
                    return;
                };
                sheet.busy = false;
                match loss {
                    // The window does not show what it would discard: these keep the folder.
                    Ok(loss) if !loss.changed.is_empty() || !loss.leftovers.is_empty() => {
                        let files = [loss.changed, loss.leftovers].concat();
                        sheet.error = Some(why_not_removed(RemoveError::Modified(files)));
                    }
                    Ok(loss) if loss.branch.is_none() && !loss.commits.is_empty() => {
                        sheet.error = Some(why_not_removed(RemoveError::Unreachable(loss.commits)));
                    }
                    Ok(loss) => sheet.removing = Some(Removal { tree, loss }),
                    Err(e) => sheet.error = Some(why_not_removed(e)),
                }
            },
            cx,
        );
        cx.notify();
    }

    /// The confirmed removal: its terminals end first, unless it is not what was shown.
    pub(super) fn remove_worktree(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = self.worktrees.open.as_mut().filter(|s| !s.busy) else {
            return;
        };
        let Some(Removal { tree, loss }) = sheet.removing.take() else {
            return;
        };
        let folder = tree.folder;
        let Some(from) = self.removal_from(&folder) else {
            return;
        };
        let Some(sheet) = &mut self.worktrees.open else {
            return;
        };
        sheet.busy = true;
        let number = sheet.number;
        let (look, at) = (from.clone(), folder.clone());
        // It was confirmed: closing the sheet does not take it back.
        self.work_worktrees(
            number,
            move |services| services.worktrees.loss(&look, &at),
            move |v, now, here, cx| {
                let refused = match now {
                    Ok(now) if now == loss => None,
                    Ok(_) => Some(RemoveError::Changed),
                    Err(e) => Some(e),
                };
                let sessions = v.sessions_in(&folder);
                // Closed by an earlier try, and not told gone since.
                let earlier: Vec<u64> = (v.worktrees.unconfirmed.get(&folder))
                    .map(|u| u.tabs.iter().copied().collect())
                    .unwrap_or_default();
                if let Some(why) = refused {
                    v.worktree_removed(&folder, Err(why), here, cx);
                } else if !(sessions.is_empty() && earlier.is_empty()) && v.cannot_end() {
                    let why = tr(
                        "No hay conexión con las terminales para cerrar las de esa carpeta",
                        "The terminals are not connected, so those of that folder cannot be closed",
                    );
                    let why = RemoveError::Git(why.into());
                    v.worktree_removed(&folder, Err(why), here, cx);
                } else {
                    let tabs: HashSet<u64> = sessions
                        .iter()
                        .filter_map(|(id, _)| v.terminals.sessions.get(*id))
                        .flat_map(|s| s.tabs.iter().map(|t| t.id))
                        .collect();
                    // The service may never have got it.
                    for &tab in &earlier {
                        v.terminals
                            .command(pr00fview_core::ports::terminal::Command::Close { tab });
                    }
                    let ended = (!(tabs.is_empty() && earlier.is_empty())).then(|| {
                        let (waiting, ended) = mpsc::channel();
                        let unconfirmed = v.worktrees.unconfirmed.entry(folder.clone());
                        let unconfirmed = unconfirmed.or_default();
                        unconfirmed.tabs.extend(tabs);
                        unconfirmed.waiting = Some(waiting);
                        ended
                    });
                    for (id, _) in sessions {
                        v.close_terminal(id, cx);
                    }
                    let (left, gone) = (from.clone(), folder.clone());
                    v.work_worktrees(
                        number,
                        move |services| {
                            if let Some(ended) = ended
                                && ended.recv_timeout(ENDING).is_err()
                            {
                                let why = tr(
                                    "Sus terminales no confirmaron que terminaron, así que la carpeta se conservó",
                                    "Its terminals did not confirm that they ended, so the folder was kept",
                                );
                                return Err(RemoveError::Git(why.into()));
                            }
                            services.worktrees.remove(&from, &folder, &loss)
                        },
                        move |v, done, here, cx| {
                            // The list may have been opened from the folder that is gone.
                            if done.is_ok()
                                && let Some(sheet) = &mut v.worktrees.open
                                && sheet.base.starts_with(&gone)
                            {
                                sheet.base = left;
                            }
                            v.worktree_removed(&gone, done, here, cx);
                        },
                        cx,
                    );
                }
            },
            cx,
        );
        cx.notify();
    }

    fn worktree_removed(
        &mut self,
        folder: &Path,
        done: Result<(), RemoveError>,
        here: bool,
        cx: &mut Context<Self>,
    ) {
        let failed = done.err().map(why_not_removed);
        if let Some(sheet) = self.worktrees.open.as_mut().filter(|_| here) {
            (sheet.busy, sheet.error) = (false, failed);
        } else if let Some(why) = failed {
            let folder = folder.display();
            self.notice = Some(localize!(
                "No se quitó {folder}: {why}",
                "{folder} was not removed: {why}"
            ));
        }
        self.read_worktrees(cx);
        self.plan_worktree(cx);
    }

    /// The keys while the sheet is open: nothing behind it may act. `false` leaves the key to
    /// the field that is being written.
    pub(super) fn worktrees_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let field = self.nav.focused(window, cx);
        let ours = matches!(field, Some(Field::Worktree | Field::WorktreeStart));
        let Some(sheet) = &mut self.worktrees.open else {
            return false;
        };
        match key {
            "escape" if sheet.removing.take().is_some() => {}
            "escape" if std::mem::take(&mut sheet.choosing) => {
                window.focus(&self.nav.field(Field::Worktree).focus_handle(cx), cx);
            }
            "escape" => self.close_worktrees(window, cx),
            // A removal is confirmed with its button, never by a key meant for the form.
            "enter" if sheet.removing.is_some() => {}
            "enter" if field == Some(Field::Worktree) => self.create_worktree(window, cx),
            "enter" => {}
            _ => return !ours,
        }
        cx.notify();
        true
    }
}

// Only Linux opens windows without a screen.
#[cfg(all(test, target_os = "linux"))]
#[path = "worktrees_tests.rs"]
mod tests;
