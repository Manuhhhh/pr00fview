//! The view of the terminals of every project: where each one is, what it does and how to
//! close it. It takes the whole main area.
use super::*;
use list::{activity_color, spinner};
use pr00fview_core::domain::terminal_overview::{
    Place, ProjectGroup, TabFacts, Tree, finished, group, place,
};
use pr00fview_core::ports::git::Entry;
use std::collections::HashSet;

/// What closes together: a whole project, or one of its working folders.
pub(in crate::ui) type Group = (bool, PathBuf);

#[derive(Default)]
pub(in crate::ui) struct Overview {
    /// Where each folder with a terminal belongs; one not read yet is a project of its own.
    places: HashMap<PathBuf, Place>,
    /// By working folder; absent until Git answers, and outside Git.
    changes: HashMap<PathBuf, Changes>,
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

/// The repository of each folder. Blocks.
fn places(services: &Services, folders: HashSet<PathBuf>) -> HashMap<PathBuf, Place> {
    folders
        .into_iter()
        .map(|folder| {
            let listed = services.worktrees.list(&folder).unwrap_or_default();
            let trees: Vec<Tree> = listed
                .into_iter()
                .map(|t| Tree {
                    folder: t.folder,
                    branch: t.branch,
                    main: t.main,
                })
                .collect();
            let at = place(&folder, &trees);
            (folder, at)
        })
        .collect()
}

fn folder_name(folder: &Path) -> String {
    folder
        .file_name()
        .unwrap_or(folder.as_os_str())
        .to_string_lossy()
        .into_owned()
}

impl ReviewView {
    pub(in crate::ui) fn overview_shown(&self) -> bool {
        self.terminals.overview.is_some()
    }

    pub(in crate::ui) fn show_overview(&mut self, cx: &mut Context<Self>) {
        self.terminals.restore = None;
        self.terminals.shown = false;
        self.terminals.overview = Some(Overview::default());
        self.sync_terminals();
        self.place_terminals(cx);
        cx.notify();
    }

    /// The rail button: opens the view, or goes back to the code.
    pub(in crate::ui) fn toggle_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if self.overview_shown() {
            self.back_to_code(window, cx);
        } else {
            self.show_overview(cx);
        }
    }

    fn place_terminals(&mut self, cx: &mut Context<Self>) {
        let sessions = self.terminals.sessions.all();
        let folders: HashSet<PathBuf> = sessions.iter().map(|s| s.cwd.clone()).collect();
        let services = self.services.clone();
        let job = cx
            .background_executor()
            .spawn(async move { places(&services, folders) });
        cx.spawn(async move |this, cx| {
            let found = job.await;
            this.update(cx, |v, cx| {
                if let Some(overview) = &mut v.terminals.overview {
                    let folders = found.values().map(|at| at.worktree.clone()).collect();
                    overview.places = found;
                    v.count_changes(folders, cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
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
                    if let (Some(overview), Ok(status)) = (&mut v.terminals.overview, status) {
                        overview.changes.insert(folder, changes(&status.entries));
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
    }

    /// Those a bulk close may end: nothing pinned and no agent in progress.
    fn closes_in_bulk(&self, id: u64) -> bool {
        self.terminals.sessions.get(id).is_some_and(|session| {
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
        if let Some(overview) = &mut self.terminals.overview {
            overview.armed = None;
        }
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
        let Some(overview) = &mut self.terminals.overview else {
            return;
        };
        if !skip && overview.armed.as_ref() != Some(&group) {
            overview.armed = Some(group);
            cx.notify();
            return;
        }
        let ids = ids.into_iter().filter(|&id| self.closes_in_bulk(id));
        let ids = ids.collect();
        self.close_all(ids, cx);
    }

    fn overview_groups(&self, cx: &App) -> Vec<ProjectGroup> {
        let Some(overview) = &self.terminals.overview else {
            return Vec::new();
        };
        let query = self
            .nav
            .field(Field::Terminals)
            .read(cx)
            .text()
            .trim()
            .to_lowercase();
        let sessions = self.terminals.sessions.all().iter();
        group(sessions.filter_map(|session| {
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
        }))
    }

    /// The close control of a header, which says so once it waits for the second press.
    fn group_button(
        &self,
        element: (&'static str, usize),
        group: Group,
        ids: Vec<u64>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let armed = self
            .terminals
            .overview
            .as_ref()
            .is_some_and(|o| o.armed.as_ref() == Some(&group));
        let count = ids.iter().filter(|&&id| self.closes_in_bulk(id)).count();
        let label = if armed {
            localize!("Confirmar: cerrar {}", "Confirm: close {}", count)
        } else {
            localize!("Cerrar {}", "Close {}", count)
        };
        small_button(element, label, count > 0).on_click(cx.listener(move |v, _, _, cx| {
            if count > 0 {
                v.close_group(group.clone(), ids.clone(), cx);
            }
        }))
    }

    fn overview_row(&self, session: &Session, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let id = session.id;
        let terminals = &self.terminals;
        let agent = terminals.session_agent(session);
        let working = terminals.session_working(session) > 0;
        let tabs = &session.tabs;
        let ended = tabs.iter().all(|t| matches!(t.state, TabState::Ended(_)));
        let (state, color) = match agent {
            Some(agent) => (
                activity_text(agent.activity),
                activity_color(agent.activity),
            ),
            None if ended => (tr("Finalizada", "Ended"), ink::muted()),
            None if session.active_tab().state == TabState::Interrupted => {
                (tr("Interrumpida", "Interrupted"), ink::muted())
            }
            None if tabs.iter().all(|t| terminals.free.contains_key(&t.id)) => {
                (tr("Libre", "Idle"), ink::muted())
            }
            None => (tr("Ejecutando", "Running"), ink::white()),
        };
        let runs = agent.map_or("shell", |a| a.agent.name());
        row()
            .id(("overview-row", id as usize))
            .gap(zpx(12.))
            .h(zpx(32.))
            .pl(zpx(44.))
            .pr(zpx(12.))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(ink::hover())))
            .on_click(cx.listener(move |v, _, window, cx| v.open_terminal(id, window, cx)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(session.name.clone()),
            )
            .child(div().w(zpx(110.)).text_color(rgb(ink::muted())).child(runs))
            .child(
                row()
                    .w(zpx(170.))
                    .gap(zpx(6.))
                    .text_color(rgb(color))
                    .when(working, |el| el.child(spinner(("overview", id as usize))))
                    .child(state),
            )
            .child(
                row()
                    .id(("overview-close", id as usize))
                    .size(zpx(24.))
                    .flex_none()
                    .justify_center()
                    .rounded(zpx(4.))
                    .hover(|s| s.bg(rgb(ink::hover_strong())))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        cx.stop_propagation();
                        v.request_close_terminal(id, cx);
                    }))
                    .child(icon(Icon::Close, ink::muted())),
            )
    }

    pub(in crate::ui) fn overview_view(&self, cx: &mut Context<Self>) -> Div {
        let done = self.finished_terminals().len();
        let header = row()
            .flex_none()
            .gap(zpx(12.))
            .px(zpx(12.))
            .py(zpx(8.))
            .border_b_1()
            .border_color(rgb(ink::line()))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("Terminales", "Terminals")),
            )
            .child(self.search_box(
                Field::Terminals,
                tr("Buscar terminales…", "Search terminals…"),
                cx,
            ))
            .child(
                small_button(
                    "close-finished",
                    localize!("Cerrar finalizadas ({})", "Close finished ({})", done),
                    done > 0,
                )
                .on_click(cx.listener(|v, _, _, cx| v.close_finished(cx))),
            );
        let mut rows: Vec<gpui::AnyElement> = Vec::new();
        for (at, project) in self.overview_groups(cx).into_iter().enumerate() {
            let ids = project.worktrees.iter().flat_map(|w| w.sessions.clone());
            let key = (true, project.folder.clone());
            rows.push(
                row()
                    .gap(zpx(12.))
                    .px(zpx(12.))
                    .pt(zpx(14.))
                    .pb(zpx(4.))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(folder_name(&project.folder)),
                    )
                    .child(self.group_button(("close-project", at), key, ids.collect(), cx))
                    .into_any_element(),
            );
            for tree in project.worktrees {
                // Unique among all of them: its first terminal is in no other folder.
                let first = tree.sessions.first().map_or(0, |&id| id as usize);
                let name = tree.branch.unwrap_or_else(|| folder_name(&tree.folder));
                let found = self
                    .terminals
                    .overview
                    .as_ref()
                    .and_then(|o| o.changes.get(&tree.folder).copied());
                let key = (false, tree.folder);
                rows.push(
                    row()
                        .gap(zpx(12.))
                        .pl(zpx(24.))
                        .pr(zpx(12.))
                        .h(zpx(28.))
                        .text_color(rgb(ink::muted()))
                        .child(div().child(name))
                        .children(found.map(counters))
                        .child(div().flex_1())
                        .child(self.group_button(
                            ("close-worktree", first),
                            key,
                            tree.sessions.clone(),
                            cx,
                        ))
                        .into_any_element(),
                );
                for id in tree.sessions {
                    if let Some(session) = self.terminals.sessions.get(id) {
                        rows.push(self.overview_row(session, cx).into_any_element());
                    }
                }
            }
        }
        let empty = rows.is_empty();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(header)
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
                                .p(zpx(16.))
                                .text_color(rgb(ink::muted()))
                                .child(tr("No hay terminales.", "No terminals.")),
                        )
                    }),
            )
    }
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
