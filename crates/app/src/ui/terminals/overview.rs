//! The side bar panel with the terminals of every project, grouped by where each one is. The
//! main area stays for the terminal itself.
use super::*;
use crate::ui::style::sized_icon;
use gpui::{MouseButton, SharedString};
use list::Name;
use pr00fview_core::domain::terminal_overview::{
    Place, ProjectGroup, TabFacts, Tree, arrange, finished, group, place,
};
use pr00fview_core::domain::{
    task_list::{Task, TaskList, TaskState},
    terminal_overview::{WorkerState, worker_state},
};
use pr00fview_core::ports::git::Entry;
use pr00fview_core::ports::terminal::{Command, Link, Process, Processes};
use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

/// A line of the task list of a project.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::ui) enum TaskRow {
    /// The header of a batch with something left.
    Batch(String),
    Task {
        id: u64,
        title: String,
        state: TaskState,
        /// What runs below the agents on its branch; `None` when that is not known.
        running: Option<Running>,
    },
}

/// The processes below the agents working on a task.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) struct Running {
    pub list: Vec<Process>,
    /// Left out by the service for being too many.
    pub more: usize,
}

impl Running {
    /// The commands the agents started; what those started in turn is part of them.
    pub(in crate::ui) fn commands(&self) -> usize {
        self.list.iter().filter(|p| p.depth == 0).count()
    }
}

/// How long a process has run, as written; `drawn` rounds the same way.
fn elapsed_shown(elapsed: Duration) -> String {
    let elapsed = elapsed.as_secs();
    match elapsed / 60 {
        0 => format!("{elapsed} s"),
        minutes => format!("{minutes} min"),
    }
}

/// An answer with only what is drawn of it.
fn drawn(processes: &Processes, timed: bool) -> Processes {
    let mut drawn = processes.clone();
    if let Processes::Running { list, helpers, .. } = &mut drawn {
        *helpers = 0;
        for process in list {
            process.cpu = Duration::ZERO;
            let shown = match timed {
                true => process.elapsed.as_secs(),
                false => 0,
            };
            // Past a minute only the minutes are written.
            let step = if shown < 60 { 1 } else { 60 };
            process.elapsed = Duration::from_secs(shown / step * step);
        }
    }
    drawn
}

/// What closes together: a whole project, or one of its working folders.
pub(in crate::ui) type Group = (bool, PathBuf);

#[derive(Default)]
pub(in crate::ui) struct Overview {
    /// None until a service supporting parallel planning sends its first list.
    pub(super) planning: Option<HashSet<u64>>,
    /// Where each folder with a terminal belongs; one not read yet is a project of its own.
    places: HashMap<PathBuf, Place>,
    /// The task list of each project, by its main folder, as last read.
    tasks: BTreeMap<PathBuf, TaskList>,
    /// Projects whose list has been read, empty or not.
    read: HashSet<PathBuf>,
    /// Projects whose list could not be read, and folders whose worktrees could not be
    /// listed, so that each is said once.
    unreadable: HashSet<PathBuf>,
    unlisted: HashSet<PathBuf>,
    /// By working folder; absent until Git answers, and outside Git.
    changes: HashMap<PathBuf, Changes>,
    /// The tasks showing what they run, by project and number.
    unfolded: Option<(PathBuf, u64)>,
    /// The tab last followed and the first task of its worker.
    followed: (Option<u64>, Option<(PathBuf, u64)>),
    /// The group whose close was pressed once.
    armed: Option<Group>,
}

/// What a working folder has not committed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Changes {
    files: usize,
    added: u32,
    removed: u32,
}

fn changes(entries: &[Entry]) -> Changes {
    // One with staged and unstaged changes is one file, with the lines of both.
    let files: HashSet<&Path> = entries.iter().map(|e| e.path.as_path()).collect();
    let lines = entries.iter().filter_map(|e| e.lines);
    let (added, removed) = lines.fold((0, 0), |(a, r), (added, removed)| (a + added, r + removed));
    Changes {
        files: files.len(),
        added,
        removed,
    }
}

/// The counters of a working folder, as the Git panel draws them. A change without lines, as
/// in a binary, still shows.
fn counters(found: Changes) -> Div {
    let part = |color, text: String| div().text_color(rgb(color)).child(text);
    row()
        .flex_none()
        .gap(zpx(6.))
        .text_size(zpx(12.))
        .when(found.added > 0, |el| {
            el.child(part(ink::green(), format!("+{}", found.added)))
        })
        .when(found.removed > 0, |el| {
            el.child(part(ink::red(), format!("−{}", found.removed)))
        })
        .when(found.files > 0 && found.added + found.removed == 0, |el| {
            let text = localize!("Cambios: {}", "Changed: {}", found.files);
            el.child(part(ink::muted(), text))
        })
}

/// What was found of each folder: its place, or why its repository could not be read.
type Found = Vec<(PathBuf, io::Result<Place>)>;

/// The repository of each folder. Blocks.
fn places(services: &Services, folders: HashSet<PathBuf>) -> Found {
    let place_in = |folder: &Path| {
        let listed = match services.worktrees.list(folder) {
            // Outside Git a folder is a project of its own.
            Err(e) if e.kind() == io::ErrorKind::Unsupported => Vec::new(),
            listed => listed?,
        };
        let trees: Vec<Tree> = listed
            .into_iter()
            .map(|t| Tree {
                folder: t.folder,
                branch: t.branch,
                main: t.main,
            })
            .collect();
        Ok(place(folder, &trees))
    };
    let found = folders.into_iter();
    found
        .map(|folder| (place_in(&folder), folder))
        .map(|(at, folder)| (folder, at))
        .collect()
}

/// How often an open panel reads the task lists again.
const TASK_POLL: std::time::Duration = std::time::Duration::from_secs(2);

pub(super) fn task_state(state: TaskState) -> (&'static str, u32) {
    match state {
        TaskState::Pending => (tr("Pendiente", "Pending"), ink::muted()),
        TaskState::InProgress => (tr("En curso", "In progress"), ink::blue()),
        TaskState::NeedsYou => (tr("Te necesita", "Needs you"), ink::amber()),
        TaskState::Reported => (tr("Reportada", "Reported"), ink::white()),
        TaskState::Done => (tr("Hecha", "Done"), ink::green()),
    }
}

fn folder_name(folder: &Path) -> String {
    folder
        .file_name()
        .unwrap_or(folder.as_os_str())
        .to_string_lossy()
        .into_owned()
}

impl ReviewView {
    /// Reads where each terminal is and what its folder has not committed. What was read
    /// before stays on screen meanwhile.
    pub(in crate::ui) fn place_terminals(&mut self, cx: &mut Context<Self>) {
        let sessions = self.terminals.sessions.all();
        let mut folders: HashSet<PathBuf> = sessions.iter().map(|s| s.cwd.clone()).collect();
        // The open project lists its tasks also without a terminal.
        folders.extend(self.root.clone());
        // Their project decides whether a command is listed.
        let commands = self.terminals.commands.iter();
        folders.extend(commands.map(|e| e.declaration.folder.clone()));
        let services = self.services.clone();
        let job = cx
            .background_executor()
            .spawn(async move { places(&services, folders) });
        cx.spawn(async move |this, cx| {
            let found = job.await;
            this.update(cx, |v, cx| {
                v.keep_places(found);
                let places = v.terminals.overview.places.values();
                let folders = places.map(|at| at.worktree.clone()).collect();
                v.count_changes(folders, cx);
                v.load_tasks(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// What could not be read now keeps where it was last found, and is said once.
    fn keep_places(&mut self, found: Found) {
        let overview = &mut self.terminals.overview;
        let mut places = HashMap::new();
        for (folder, at) in found {
            match at {
                Ok(at) => {
                    overview.unlisted.remove(&folder);
                    places.insert(folder, at);
                }
                Err(e) => {
                    if let Some(last) = overview.places.get(&folder) {
                        places.insert(folder.clone(), last.clone());
                    }
                    if overview.unlisted.insert(folder.clone()) {
                        let folder = folder.display();
                        self.notice = Some(localize!(
                            "No se pudieron leer los worktrees de {folder}: {e}",
                            "Could not read the worktrees of {folder}: {e}"
                        ));
                    }
                }
            }
        }
        overview.places = places;
    }

    /// Asks Git about each working folder apart, so a slow one delays only itself.
    fn count_changes(&mut self, folders: HashSet<PathBuf>, cx: &mut Context<Self>) {
        for folder in folders {
            let services = self.services.clone();
            let asked = folder.clone();
            let job = cx
                .background_executor()
                .spawn(async move { services.git.status(&asked) });
            cx.spawn(async move |this, cx| {
                let status = job.await;
                this.update(cx, |v, cx| {
                    if let Ok(status) = status {
                        let found = changes(&status.entries);
                        v.terminals.overview.changes.insert(folder, found);
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
    }

    /// The terminals working on `branch` of `project`: those with an agent or spawned by
    /// another, with something still running.
    fn branch_sessions<'a>(
        &'a self,
        project: &'a Path,
        branch: &'a str,
    ) -> impl Iterator<Item = &'a pr00fview_core::domain::terminal::Session> {
        let terminals = &self.terminals;
        terminals.sessions.all().iter().filter(move |session| {
            let on_branch = terminals
                .overview
                .places
                .get(&session.cwd)
                .is_some_and(|at| at.project == project && at.branch.as_deref() == Some(branch));
            let running = session
                .tabs
                .iter()
                .any(|t| matches!(t.state, TabState::Starting | TabState::Live));
            let worker = terminals.sessions.orchestrator(session.id).is_some()
                || terminals.session_agent(session).is_some();
            on_branch && running && worker
        })
    }

    /// How those terminals are. `None` without any.
    fn branch_worker(&self, project: &Path, branch: &str) -> Option<WorkerState> {
        let mut found = self.branch_sessions(project, branch).peekable();
        found.peek()?;
        let tabs = found.flat_map(|session| &session.tabs);
        let tabs = tabs.map(|t| self.terminals.agent(t.id).and_then(|a| a.activity));
        Some(worker_state(tabs.collect::<Vec<_>>()))
    }

    /// The tab of the agent working on `branch`: the one that waits on the user before
    /// any other, then a spawned one.
    fn branch_tab(&self, project: &Path, branch: &str) -> Option<u64> {
        let tabs = self.branch_sessions(project, branch).flat_map(|session| {
            let spawned = self.terminals.sessions.orchestrator(session.id).is_some();
            session.tabs.iter().map(move |tab| (spawned, tab))
        });
        tabs.filter(|(_, tab)| matches!(tab.state, TabState::Starting | TabState::Live))
            .max_by_key(|(spawned, tab)| {
                let agent = self.terminals.agent(tab.id);
                let activity = agent.map(|a| a.activity);
                let waits = activity.is_some_and(|a| worker_state([a]) == WorkerState::NeedsYou);
                (waits, agent.is_some(), *spawned)
            })
            .map(|(_, tab)| tab.id)
    }

    /// Shows the terminal of the worker of a task that is under way. False, changing
    /// nothing, for any other task.
    pub(in crate::ui) fn show_task_worker(
        &mut self,
        project: &Path,
        id: u64,
        cx: &mut Context<Self>,
    ) -> bool {
        let list = self.terminals.overview.tasks.get(project);
        let task = list.and_then(|list| list.tasks.iter().find(|t| t.id == id && !t.done));
        let branch = task.and_then(|t| t.branch.as_deref());
        let Some(tab) = branch.and_then(|branch| self.branch_tab(project, branch)) else {
            return false;
        };
        self.select_tab_of(tab, cx);
        true
    }

    pub(super) fn branch_running(&self, project: &Path, branch: &str) -> Option<Running> {
        let mut found = None;
        for session in self.branch_sessions(project, branch) {
            for tab in &session.tabs {
                match self.terminals.processes.get(&tab.id) {
                    Some(Processes::Running { list, more, .. }) => {
                        let running: &mut Running = found.get_or_insert_default();
                        running.list.extend(list.iter().cloned());
                        running.more += more;
                    }
                    Some(Processes::NoAgent) => {
                        found.get_or_insert_default();
                    }
                    Some(Processes::Unavailable) | None => {}
                }
            }
        }
        found
    }

    /// Asks what runs below the agents of the tasks left to do. The service reads it, and a
    /// window from before it was added is never answered.
    pub(in crate::ui) fn ask_processes(&mut self) {
        let mut tabs = Vec::new();
        for (project, list) in &self.terminals.overview.tasks {
            let branches = list.tasks.iter().filter(|t| !t.done);
            for branch in branches.filter_map(|t| t.branch.as_deref()) {
                let sessions = self.branch_sessions(project, branch);
                tabs.extend(sessions.flat_map(|s| s.tabs.iter().map(|t| t.id)));
            }
        }
        tabs.sort_unstable();
        tabs.dedup();
        let watched = self.terminals.window_active && self.tasks_listed();
        if tabs.is_empty() {
            self.terminals.processes.clear();
        } else if watched && self.terminals.link == Link::Connected {
            self.terminals.command(Command::Processes(tabs));
        }
    }

    /// Keeps the answer and says whether it changes what is on screen: the processor time
    /// is never drawn, and the elapsed one only inside an open task.
    pub(super) fn hear_processes(&mut self, found: Vec<(u64, Processes)>) -> bool {
        let found: HashMap<u64, Processes> = found.into_iter().collect();
        let timed = self.terminals.overview.unfolded.is_some();
        let old = &self.terminals.processes;
        let same = old.len() == found.len()
            && found.iter().all(|(tab, new)| {
                old.get(tab)
                    .is_some_and(|old| drawn(old, timed) == drawn(new, timed))
            });
        self.terminals.processes = found;
        !same
    }

    pub(in crate::ui) fn toggle_task(&mut self, key: (PathBuf, u64), cx: &mut Context<Self>) {
        let unfolded = &mut self.terminals.overview.unfolded;
        *unfolded = (unfolded.as_ref() != Some(&key)).then_some(key);
        cx.notify();
    }

    /// Unfolds a task and shows the terminal of its worker. False for one without a
    /// worker, which is only folded or unfolded.
    pub(in crate::ui) fn press_task(
        &mut self,
        project: &Path,
        id: u64,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = (project.to_path_buf(), id);
        let shown = self.show_task_worker(project, id, cx);
        if shown {
            self.terminals.overview.unfolded = Some(key);
            cx.notify();
        } else {
            self.toggle_task(key, cx);
        }
        shown
    }

    /// The tasks left to do by the worker whose terminal is on screen.
    fn window_tasks(&self) -> Vec<(PathBuf, u64)> {
        let shown = self.terminals.shown.then(|| self.terminals.current_tab());
        let Some(session) = shown
            .flatten()
            .and_then(|tab| self.terminals.session_of(tab.id))
        else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for (project, list) in &self.terminals.overview.tasks {
            for task in list.batches().into_iter().flat_map(|batch| batch.tasks) {
                let branch = task.branch.as_deref().filter(|_| !task.done);
                if branch.is_some_and(|branch| {
                    self.branch_sessions(project, branch)
                        .any(|s| s.id == session)
                }) {
                    found.push((project.clone(), task.id));
                }
            }
        }
        found
    }

    /// Moving to another window unfolds the task of its worker, or none. Until then what
    /// was folded or unfolded by hand stays. Says whether it looked again.
    pub(in crate::ui) fn follow_window(&mut self) -> bool {
        let tasks = self.window_tasks();
        let shown = self.terminals.shown.then(|| self.terminals.current_tab());
        let now = (shown.flatten().map(|tab| tab.id), tasks.first().cloned());
        let overview = &mut self.terminals.overview;
        if overview.followed == now {
            return false;
        }
        let same_tab = overview.followed.0 == now.0;
        overview.followed = now;
        let kept = overview.unfolded.as_ref();
        if !(same_tab && kept.is_some_and(|key| tasks.contains(key))) {
            overview.unfolded = tasks.into_iter().next();
        }
        true
    }

    /// Whether a task is unfolded, and whether it is also that of the window on screen.
    pub(in crate::ui) fn task_focus(&self, project: &Path, id: u64) -> (bool, bool) {
        let key = (project.to_path_buf(), id);
        let open = self.terminals.overview.unfolded.as_ref() == Some(&key);
        (open, open && self.window_tasks().contains(&key))
    }

    pub(super) fn task_status(&self, project: &Path, task: &Task) -> TaskState {
        let branch = task.branch.as_deref().filter(|_| !task.done);
        task.state(branch.and_then(|branch| self.branch_worker(project, branch)))
    }

    pub(super) fn tasks_of(&self, project: &Path) -> Option<&TaskList> {
        if !crate::ui::ai::enabled(pr00fview_core::domain::agent::AiFeature::Agents) {
            return None;
        }
        self.terminals.overview.tasks.get(project)
    }

    /// The task list of `project` as the panel draws it, the current batch first.
    pub(in crate::ui) fn task_rows(&self, project: &Path) -> Vec<TaskRow> {
        let Some(list) = self.tasks_of(project) else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        for batch in list.batches() {
            if batch.finished {
                continue;
            }
            rows.push(TaskRow::Batch(batch.name.into()));
            for task in batch.tasks {
                let state = self.task_status(project, task);
                let branch = task.branch.as_deref().filter(|_| !task.done);
                rows.push(TaskRow::Task {
                    id: task.id,
                    title: task.title.clone(),
                    state,
                    running: branch.and_then(|branch| self.branch_running(project, branch)),
                });
            }
        }
        rows
    }

    /// Where `folder` was last found to be.
    #[cfg(all(test, target_os = "linux"))]
    pub(in crate::ui) fn place_of(&self, folder: &Path) -> Option<&Place> {
        self.terminals.overview.places.get(folder)
    }

    /// What Git and the store would have answered.
    #[cfg(all(test, target_os = "linux"))]
    pub(in crate::ui) fn assume_tasks(&mut self, places: &[Place], project: &Path, list: TaskList) {
        let places = places.iter().map(|at| (at.worktree.clone(), at.clone()));
        self.terminals.overview.places = places.collect();
        self.terminals.overview.tasks = BTreeMap::from([(project.to_path_buf(), list)]);
        self.terminals.overview.read.insert(project.to_path_buf());
    }

    /// Reads the task list of every project the panel knows, off the GPUI thread.
    pub(in crate::ui) fn load_tasks(&mut self, cx: &mut Context<Self>) {
        let places = self.terminals.overview.places.values();
        let projects: HashSet<PathBuf> = places.map(|at| at.project.clone()).collect();
        let read = self.services.tasks;
        let job = cx.background_executor().spawn(async move {
            projects
                .into_iter()
                .map(|project| (read(&project), project))
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let found = job.await;
            this.update(cx, |v, cx| {
                let mut tasks = BTreeMap::new();
                for (read, project) in found {
                    let overview = &mut v.terminals.overview;
                    match read {
                        Ok(list) => {
                            overview.unreadable.remove(&project);
                            overview.read.insert(project.clone());
                            if !list.tasks.is_empty() {
                                tasks.insert(project, list);
                            }
                        }
                        Err(e) => {
                            // What was read before stays on screen.
                            if let Some(last) = overview.tasks.get(&project) {
                                tasks.insert(project.clone(), last.clone());
                            }
                            if overview.unreadable.insert(project) {
                                v.notice = Some(localize!(
                                    "No se pudo leer la lista de tareas: {e}",
                                    "Could not read the task list: {e}"
                                ));
                            }
                        }
                    }
                }
                if v.terminals.overview.tasks != tasks {
                    v.terminals.overview.tasks = tasks;
                    cx.notify();
                }
                if v.follow_window() {
                    cx.notify();
                }
                v.ask_processes();
            })
            .ok();
        })
        .detach();
    }

    /// Whether the panel beside the terminal is on the tasks. With AI agents off there is
    /// no task list, only the commands the view may still hold.
    pub(in crate::ui) fn tasks_view(&self) -> bool {
        crate::ui::ai::enabled(pr00fview_core::domain::agent::AiFeature::Agents)
            && self.beside_view() == crate::ui::settings::BesideView::Tasks
    }

    /// Whether a task list is on screen: the Tasks view beside the terminal.
    pub(in crate::ui) fn tasks_listed(&self) -> bool {
        self.terminals.shown && self.terminals.diff.open && self.tasks_view()
    }

    /// Whether both folders are of one repository, in any of its worktrees. Until Git
    /// answered for them, only the same folder is.
    pub(in crate::ui) fn same_project(&self, one: &Path, other: &Path) -> bool {
        let place = |folder| self.terminals.overview.places.get(folder);
        let both = place(one).zip(place(other));
        one == other || both.is_some_and(|(a, b)| a.project == b.project)
    }

    /// The project of the terminal on screen, once read.
    fn selected_project(&self) -> Option<&PathBuf> {
        let selected = self.terminals.selected;
        let session = selected.and_then(|id| self.terminals.sessions.get(id))?;
        let at = self.terminals.overview.places.get(&session.cwd)?;
        Some(&at.project)
    }

    /// What the Tasks view shows, apart from what each task runs; `None` before its list
    /// was read.
    pub(in crate::ui) fn tasks_digest(&self) -> Option<(u64, u64)> {
        let project = self.selected_project()?;
        if !self.terminals.overview.read.contains(project) {
            return None;
        }
        let mut rows = self.task_rows(project);
        for row in &mut rows {
            if let TaskRow::Task { running, .. } = row {
                *running = None;
            }
        }
        use crate::ui::terminal_diff::digest;
        Some((digest(project), digest(format!("{rows:?}"))))
    }

    /// The service is authoritative, including after reconnecting to a running session.
    pub(in crate::ui) fn planning_target(&self) -> Result<(u64, bool), &'static str> {
        let terminal = tr(
            "Abrí un agente en una terminal para coordinar tareas.",
            "Open a terminal agent to coordinate tasks.",
        );
        let tab = self.terminals.current_tab().ok_or(terminal)?.id;
        if self.terminals.sessions.is_worker(tab) {
            return Err(tr(
                "Se configura en el orquestador.",
                "Set this in the orchestrator tab.",
            ));
        }
        self.terminals.agent(tab).ok_or(terminal)?;
        let tabs = self.terminals.overview.planning.as_ref().ok_or(tr(
            "Reiniciá el servicio de terminales para habilitar esta opción.",
            "Restart the terminal service to enable this option.",
        ))?;
        let on = tabs.contains(&tab);
        if !on && !crate::ui::ai::enabled(AiFeature::Spawn) {
            return Err(tr(
                "Habilitá la creación de agentes en Ajustes.",
                "Enable worker spawning in Settings.",
            ));
        }
        Ok((tab, on))
    }

    fn planning_control(&self, cx: &mut Context<Self>) -> Div {
        use crate::ui::style::{row, switch};
        let target = self.planning_target();
        let busy = target.is_ok_and(|(tab, _)| {
            matches!(
                self.terminals.agent(tab).and_then(|p| p.activity),
                Some(Activity::Working | Activity::AwaitingReply)
            )
        });
        let note = match target {
            Err(why) => why,
            Ok(_) if busy => tr(
                "Las instrucciones se pegan cuando quede libre, para los próximos pedidos.",
                "Instructions are pasted once it is idle, for the prompts after.",
            ),
            Ok(_) => tr(
                "Al cambiar, se pegan instrucciones en esta pestaña. Envialas con tu pedido.",
                "Switching pastes instructions here. Send them with your request.",
            ),
        };
        let label = tr("Planificación en paralelo", "Parallel planning");
        let header = row().gap(zpx(8.)).items_center().child(
            row()
                .gap(zpx(6.))
                .items_center()
                .flex_1()
                .min_w_0()
                .child(label)
                .child(crate::ui::style::planning_info("plan-tasks-info")),
        );
        let header = match target {
            Ok((tab, on)) => header.child(switch("plan-tasks".into(), on).on_click(cx.listener(
                move |v, _, _, _| {
                    if v.planning_target() == Ok((tab, on)) {
                        v.terminals.command(Command::Planning { tab, on: !on });
                    }
                },
            ))),
            Err(_) => header,
        };
        div()
            .px(zpx(12.))
            .py(zpx(6.))
            .child(header)
            .child(div().mt(zpx(4.)).text_color(rgb(ink::muted())).child(note))
    }

    /// The tasks of the project of the terminal on screen.
    pub(in crate::ui) fn project_tasks(&self, cx: &mut Context<Self>) -> Div {
        let project = self.selected_project();
        let note = |text: &'static str| {
            div()
                .p(zpx(12.))
                .text_color(rgb(ink::muted()))
                .child(text)
                .into_any_element()
        };
        let rows = match project {
            None => vec![note(tr("Leyendo las tareas…", "Reading the tasks…"))],
            Some(project) => {
                let mut rows = self.task_list_view(project, "beside-batch", cx);
                if rows.is_empty() {
                    rows.push(note(tr("Sin tareas pendientes", "No outstanding tasks")));
                }
                rows
            }
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .children(project.map(|project| {
                let of = project.clone();
                row()
                    .flex_none()
                    .px(zpx(12.))
                    .py(zpx(6.))
                    .gap(zpx(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::BOLD)
                            .child(folder_name(project)),
                    )
                    .child(
                        small_button("task-history", tr("Historial", "History").into(), true)
                            .on_click(
                                cx.listener(move |v, _, _, cx| v.open_task_history(of.clone(), cx)),
                            ),
                    )
            }))
            .child(
                div()
                    .id("beside-tasks")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    // An integrated agent has its switch under its box.
                    .children(
                        self.terminals
                            .current_tab()
                            .is_none_or(|tab| !self.terminals.sessions.is_integrated(tab.id))
                            .then(|| self.planning_control(cx)),
                    )
                    .children(rows)
                    // Scroll the last task clear of the floating card and its shadow.
                    .when(self.commands_viewable(), |el| {
                        el.child(div().h(zpx(16.)).flex_none())
                    }),
            )
    }

    /// Notices what agents write to the task lists while one is on screen.
    pub(in crate::ui) fn watch_tasks(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TASK_POLL).await;
                let looked = this.update(cx, |v, cx| {
                    if v.terminals.shown && v.terminals.diff.open {
                        v.load_tasks(cx);
                    }
                });
                if looked.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// The task list of `project`, under its header: a box for each batch, so where one
    /// ends and the next begins is plain. `place` keeps its ids apart.
    fn task_list_view(
        &self,
        project: &Path,
        place: &'static str,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let mut rows = self.task_rows(project).into_iter().peekable();
        let mut batches = Vec::new();
        while let Some(TaskRow::Batch(name)) = rows.next() {
            let id = SharedString::from(format!("{place}-{}-{}", project.display(), batches.len()));
            let card = div()
                .id(id)
                .flex_none()
                .flex()
                .flex_col()
                .mx(zpx(8.))
                .mt(zpx(10.))
                .rounded(zpx(6.))
                .border_1()
                .border_color(rgb(ink::line()))
                .overflow_hidden()
                .text_size(zpx(12.));
            let mut tasks = Vec::new();
            while let Some(task @ TaskRow::Task { .. }) =
                rows.next_if(|row| matches!(row, TaskRow::Task { .. }))
            {
                tasks.push(task);
            }
            let done = tasks.iter().filter(|task| {
                matches!(
                    task,
                    TaskRow::Task {
                        state: TaskState::Done,
                        ..
                    }
                )
            });
            let (done, total) = (done.count(), tasks.len());
            let card = card
                .child(
                    row()
                        .h(zpx(26.))
                        .px(zpx(8.))
                        .gap(zpx(6.))
                        .bg(rgb(ink::hover()))
                        .child(
                            div()
                                .flex_1()
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(ink::white()))
                                .child(localize!("Tanda {}", "Batch {}", name)),
                        )
                        .child(
                            div()
                                .text_color(rgb(ink::muted()))
                                .child(format!("{done}/{total}")),
                        ),
                )
                // How much of the batch is done.
                .child(
                    div().h(zpx(2.)).bg(rgb(ink::line())).child(
                        div()
                            .h_full()
                            .w(gpui::relative(done as f32 / total.max(1) as f32))
                            .bg(rgb(ink::green())),
                    ),
                )
                .children(
                    tasks
                        .into_iter()
                        .filter_map(|task| self.task_card(project, task, cx)),
                );
            batches.push(card.into_any_element());
        }
        batches
    }

    /// One task: its state at a glance. Pressed, it unfolds what it runs and shows the
    /// terminal of its worker; its second line folds and unfolds without moving.
    fn task_card(
        &self,
        project: &Path,
        task: TaskRow,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<Div>> {
        let TaskRow::Task {
            id,
            title,
            state,
            running,
        } = task
        else {
            return None;
        };
        let (said, color) = task_state(state);
        let key = (project.to_path_buf(), id);
        let (open, lit) = self.task_focus(project, id);
        let element = |what: &str| SharedString::from(format!("task-{what}-{id}"));
        let mark = match state {
            TaskState::InProgress => list::spinner(element("turning")),
            TaskState::Pending => div().child("○").into_any_element(),
            TaskState::NeedsYou => div().child("!").into_any_element(),
            TaskState::Reported => div().child("◆").into_any_element(),
            TaskState::Done => div().child("✓").into_any_element(),
        };
        let count = running.as_ref().map_or(0, Running::commands);
        let count = (count > 0).then(|| {
            div()
                .px(zpx(6.))
                .rounded(zpx(8.))
                .bg(rgb(if lit { ink::hover() } else { ink::selected() }))
                .text_color(rgb(ink::blue()))
                .child(localize!("Comandos: {count}", "Commands: {count}"))
        });
        let (press, toggle) = (key.clone(), key.clone());
        let title = div()
            .flex_1()
            .min_w_0()
            .when(!open, |el| el.truncate())
            .child(title);
        Some(
            div()
                .id(element("row"))
                .flex()
                .flex_col()
                .px(zpx(8.))
                .py(zpx(5.))
                .gap(zpx(2.))
                .border_l_2()
                .border_color(rgb(color))
                .cursor_pointer()
                .when(lit, |el| el.bg(rgb(ink::selected())))
                .when(!lit, |el| el.hover(|s| s.bg(rgb(ink::hover_soft()))))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |v, e: &gpui::MouseDownEvent, _, cx| {
                        v.open_task_menu(key.0.clone(), key.1, e.position, cx)
                    }),
                )
                .on_click(cx.listener(move |v, _, window, cx| {
                    if v.press_task(&press.0, press.1, cx) {
                        window.focus(&v.terminals.focus, cx);
                    }
                }))
                .child(
                    row()
                        .gap(zpx(6.))
                        .child(
                            div()
                                .flex_none()
                                .w(zpx(12.))
                                .text_color(rgb(color))
                                .child(mark),
                        )
                        .child(title)
                        .child(
                            div()
                                .flex_none()
                                .text_color(rgb(ink::muted()))
                                .child(format!("#{id}")),
                        ),
                )
                .child(
                    row()
                        .id(element("details"))
                        .rounded(zpx(4.))
                        .hover(|s| s.bg(rgb(ink::hover_strong())))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            // Not also a press on the card.
                            cx.stop_propagation();
                            v.toggle_task(toggle.clone(), cx);
                        }))
                        .gap(zpx(6.))
                        .pl(zpx(18.))
                        .text_size(zpx(11.))
                        .child(div().text_color(rgb(color)).child(said))
                        .children(count)
                        .child(div().flex_1())
                        .child(div().text_color(rgb(ink::muted())).child(if open {
                            "▾"
                        } else {
                            "▸"
                        })),
                )
                .when(open, |el| el.child(processes(state, running))),
        )
    }

    /// Those a bulk close may end: nothing pinned, no agent in progress and no workers,
    /// which only the question of its own close may take.
    fn closes_in_bulk(&self, id: u64) -> bool {
        let alone = self.workers_warning(id).is_none();
        alone
            && self.terminals.sessions.get(id).is_some_and(|session| {
                !session
                    .tabs
                    .iter()
                    .any(|t| self.pinned(&WindowRef::Tab(t.id)) || self.busy(t.id))
            })
    }

    pub(in crate::ui) fn finished_terminals(&self) -> Vec<u64> {
        let terminals = &self.terminals;
        let sessions = terminals.sessions.all().iter();
        sessions
            .filter(|session| {
                finished(session.tabs.iter().map(|tab| TabFacts {
                    state: tab.state,
                    idle: terminals.free.contains_key(&tab.id),
                    agent: terminals.agent(tab.id).is_some(),
                }))
            })
            .map(|session| session.id)
            .filter(|&id| self.closes_in_bulk(id))
            .collect()
    }

    fn close_all(&mut self, ids: Vec<u64>, cx: &mut Context<Self>) {
        self.terminals.overview.armed = None;
        // Nothing is dropped from the list that the service would go on running.
        if !self.cannot_end() {
            for id in ids {
                self.close_terminal(id, cx);
            }
        }
        cx.notify();
    }

    pub(in crate::ui) fn close_finished(&mut self, cx: &mut Context<Self>) {
        let ids = self.finished_terminals();
        self.close_all(ids, cx);
    }

    /// The first press asks for a second one, unless the user chose not to be asked.
    pub(in crate::ui) fn close_group(
        &mut self,
        group: Group,
        ids: Vec<u64>,
        cx: &mut Context<Self>,
    ) {
        let skip = self.terminals.close_without_asking;
        let overview = &mut self.terminals.overview;
        if !skip && overview.armed.as_ref() != Some(&group) {
            overview.armed = Some(group);
            cx.notify();
            return;
        }
        let ids = ids.into_iter().filter(|&id| self.closes_in_bulk(id));
        let ids = ids.collect();
        self.close_all(ids, cx);
    }

    /// What the working folder of `cwd` has not committed, once read.
    fn changes_of(&self, cwd: &Path) -> Option<Changes> {
        let overview = &self.terminals.overview;
        let at = overview.places.get(cwd)?;
        overview.changes.get(&at.worktree).copied()
    }

    pub(in crate::ui) fn overview_groups(&self, cx: &App) -> Vec<ProjectGroup> {
        let overview = &self.terminals.overview;
        let query = self
            .nav
            .field(Field::Terminals)
            .read(cx)
            .text()
            .trim()
            .to_lowercase();
        let sessions = self.terminals.sessions.all().iter();
        let mut groups = group(sessions.filter_map(|session| {
            let at = overview.places.get(&session.cwd).cloned();
            let at = at.unwrap_or_else(|| place(&session.cwd, &[]));
            let found = [
                session.name.as_str(),
                &folder_name(&at.project),
                at.branch.as_deref().unwrap_or_default(),
            ]
            .iter()
            .any(|text| text.to_lowercase().contains(&query));
            found.then_some((session.id, at))
        }));
        // The project open in the window comes first; the others keep their order.
        let open = self
            .root
            .as_ref()
            .and_then(|root| overview.places.get(root));
        groups.sort_by_key(|group| open.is_none_or(|at| at.project != group.folder));
        groups
    }

    /// The close control of a header: a quiet × in line with those of the rows, seen while the
    /// pointer is on the header. Once pressed it stays and says what a second press does.
    fn group_close(
        &self,
        element: (&'static str, usize),
        group: Group,
        ids: Vec<u64>,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<Div>> {
        let armed = self.terminals.overview.armed.as_ref() == Some(&group);
        let count = ids.iter().filter(|&&id| self.closes_in_bulk(id)).count();
        let hover: gpui::SharedString =
            localize!("Cerrar terminales: {}", "Close terminals: {}", count).into();
        let control = row()
            .id(element)
            .flex_none()
            .h(zpx(22.))
            .min_w(zpx(22.))
            .justify_center()
            .rounded(zpx(4.))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(ink::hover_strong())))
            .on_click(
                cx.listener(move |v, _, _, cx| v.close_group(group.clone(), ids.clone(), cx)),
            );
        (count > 0).then(|| match armed {
            true => control
                .px(zpx(8.))
                .bg(rgb(ink::hover()))
                .text_size(zpx(11.))
                .text_color(rgb(ink::red()))
                .child(localize!("¿Cerrar {}?", "Close {}?", count)),
            false => control
                .invisible()
                .group_hover(element_group(element), |s| s.visible())
                .tooltip(move |_, cx| cx.new(|_| Name(hover.clone())).into())
                .child(icon(Icon::Close, ink::muted())),
        })
    }

    pub(in crate::ui) fn terminals_panel(&self, cx: &mut Context<Self>) -> Div {
        let done = self.finished_terminals().len();
        let mut rows: Vec<gpui::AnyElement> = Vec::new();
        let workers = self.worker_summaries();
        let groups = self.overview_groups(cx);
        let searched = self
            .nav
            .field(Field::Terminals)
            .read(cx)
            .text()
            .trim()
            .is_empty();
        for (at, project) in groups.into_iter().enumerate() {
            let sessions = project.worktrees.iter().flat_map(|w| w.sessions.clone());
            let ids: Vec<u64> = sessions.collect();
            let total = ids.len();
            let key = (true, project.folder.clone());
            let element = ("close-project", at);
            rows.push(
                row()
                    .group(element_group(element))
                    .gap(zpx(8.))
                    .px(zpx(12.))
                    .h(zpx(28.))
                    .when(at > 0, |el| {
                        el.mt(zpx(8.)).border_t_1().border_color(rgb(ink::line()))
                    })
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(ink::white()))
                            .child(folder_name(&project.folder)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(zpx(11.))
                            .text_color(rgb(ink::muted()))
                            .child(total.to_string()),
                    )
                    .children(self.group_close(element, key, ids, cx))
                    .into_any_element(),
            );
            // A worker goes under its orchestrator, whatever folder it works in.
            let sessions = &self.terminals.sessions;
            let arranged = arrange(&project, |id| sessions.orchestrator(id));
            for (place, (folder, under)) in arranged.into_iter().enumerate() {
                let tree = &project.worktrees[folder];
                let shown: HashSet<u64> = under.iter().map(|row| row.0).collect();
                // The header closes the terminals of its folder, not the workers elsewhere.
                let own = tree.sessions.iter().copied();
                let own: Vec<u64> = own.filter(|id| shown.contains(id)).collect();
                // Unique among all of them: its first terminal is in no other folder.
                let first = tree.sessions.first().map_or(0, |&id| id as usize);
                let name = tree.branch.clone();
                let name = name.unwrap_or_else(|| folder_name(&tree.folder));
                let found = self.terminals.overview.changes.get(&tree.folder).copied();
                let key = (false, tree.folder.clone());
                let element = ("close-worktree", first);
                rows.push(
                    row()
                        .group(element_group(element))
                        .gap(zpx(6.))
                        .px(zpx(12.))
                        .h(zpx(24.))
                        // A line between one working folder and the next.
                        .when(place > 0, |el| {
                            el.mt(zpx(6.)).border_t_1().border_color(rgb(ink::white()))
                        })
                        .text_size(zpx(12.))
                        .text_color(rgb(ink::muted()))
                        .child(sized_icon(Icon::Git, ink::muted(), 0.75))
                        .child(div().min_w_0().truncate().child(name))
                        .children(found.map(counters))
                        .child(div().flex_1())
                        .children(self.group_close(element, key, own, cx))
                        .into_any_element(),
                );
                // A search also finds the collapsed workers.
                let under = match searched {
                    true => {
                        let ids: Vec<u64> = under.iter().map(|row| row.0).collect();
                        sessions.shown_under(&ids, self.terminals.selected)
                    }
                    false => under,
                };
                for (id, guides) in under {
                    let Some(session) = self.terminals.sessions.get(id) else {
                        continue;
                    };
                    // One that works elsewhere says where, and what it has not committed.
                    let here = tree.sessions.contains(&id);
                    let elsewhere = (!here).then(|| self.changes_of(&session.cwd)).flatten();
                    let row = self.terminal_row(session, here, &guides, &workers, cx);
                    rows.push(
                        div()
                            .pl(zpx(12.))
                            .child(row.children(elsewhere.map(counters)))
                            .into_any_element(),
                    );
                }
            }
        }
        let empty = rows.is_empty();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .children(self.terminal_service_notice())
            .child(
                div()
                    .id("overview-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(rows)
                    .when(empty, |el| {
                        el.child(
                            div()
                                .p(zpx(12.))
                                .text_color(rgb(ink::muted()))
                                .child(tr("No hay terminales.", "No terminals.")),
                        )
                    }),
            )
            // At the foot, apart from the list, so it never moves what is about to be pressed.
            .when(done > 0, |el| {
                el.child(
                    row()
                        .id("close-finished")
                        .flex_none()
                        .h(zpx(32.))
                        .px(zpx(12.))
                        .border_t_1()
                        .border_color(rgb(ink::line()))
                        .text_size(zpx(12.))
                        .text_color(rgb(ink::muted()))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(ink::hover())).text_color(rgb(ink::white())))
                        .on_click(cx.listener(|v, _, _, cx| v.close_finished(cx)))
                        .child(
                            div()
                                .flex_1()
                                .child(tr("Cerrar finalizadas", "Close finished")),
                        )
                        .child(done.to_string()),
                )
            })
    }
}

/// What an open task runs, or why nothing is listed.
pub(super) fn processes(state: TaskState, running: Option<Running>) -> Div {
    let list = div()
        .flex()
        .flex_col()
        .pl(zpx(18.))
        .gap(zpx(2.))
        .text_size(zpx(11.))
        .text_color(rgb(ink::muted()));
    let Some(running) = running else {
        return list.child(match state {
            TaskState::Done => tr("Terminada.", "Finished."),
            _ => tr(
                "No se sabe qué comandos corre.",
                "Its commands are not known.",
            ),
        });
    };
    if running.list.is_empty() && running.more == 0 {
        return list.child(tr("Ningún comando en ejecución.", "No command is running."));
    }
    let more = running.more;
    list.children(running.list.into_iter().map(|process| {
        let elapsed = elapsed_shown(process.elapsed);
        row()
            .gap(zpx(6.))
            .pl(zpx(10. * process.depth as f32))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(rgb(ink::text()))
                    .child(process.command),
            )
            .child(div().flex_none().child(elapsed))
    }))
    .when(more > 0, |el| {
        el.child(localize!(
            "Y {more} procesos más",
            "And {more} more processes"
        ))
    })
}

/// The hover group of a header, unique for each one.
fn element_group((kind, at): (&'static str, usize)) -> gpui::SharedString {
    format!("{kind}-{at}").into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pr00fview_core::ports::git::Group as Staging;

    fn entry(path: &str, group: Staging, lines: Option<(u32, u32)>) -> Entry {
        Entry {
            group,
            path: path.into(),
            old_path: None,
            status: 'M',
            lines,
        }
    }

    #[test]
    fn the_lines_of_a_worktree_add_up_and_a_file_counts_once() {
        let found = changes(&[
            entry("a", Staging::Staged, Some((10, 2))),
            entry("a", Staging::Unstaged, Some((2, 1))),
            entry("logo.png", Staging::Untracked, None),
        ]);
        assert_eq!(
            found,
            Changes {
                files: 2,
                added: 12,
                removed: 3
            }
        );
        assert_eq!(changes(&[]), Changes::default());
    }
}
