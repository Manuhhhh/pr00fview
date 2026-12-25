//! The side bar panel with the terminals of every project, grouped by where each one is. The
//! main area stays for the terminal itself.
use super::*;
use crate::ui::style::sized_icon;
use list::Name;
use pr00fview_core::domain::terminal_overview::{
    Place, ProjectGroup, TabFacts, Tree, arrange, finished, group, place,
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
    /// Reads where each terminal is and what its folder has not committed. What was read
    /// before stays on screen meanwhile.
    pub(in crate::ui) fn place_terminals(&mut self, cx: &mut Context<Self>) {
        let sessions = self.terminals.sessions.all();
        let folders: HashSet<PathBuf> = sessions.iter().map(|s| s.cwd.clone()).collect();
        let services = self.services.clone();
        let job = cx
            .background_executor()
            .spawn(async move { places(&services, folders) });
        cx.spawn(async move |this, cx| {
            let found = job.await;
            this.update(cx, |v, cx| {
                let folders = found.values().map(|at| at.worktree.clone()).collect();
                v.terminals.overview.places = found;
                v.count_changes(folders, cx);
                cx.notify();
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

    fn overview_groups(&self, cx: &App) -> Vec<ProjectGroup> {
        let overview = &self.terminals.overview;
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
        for (at, project) in self.overview_groups(cx).into_iter().enumerate() {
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
