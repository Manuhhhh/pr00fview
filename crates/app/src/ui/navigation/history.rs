//! The history of the current branch in the Git panel, and a commit in the comparison of the
//! changes, read-only. Everything is read through the `GitRead` port off the UI thread.
use super::super::settings::{self, GitTab};
use super::git::{GitView, Section};
use super::*;
use crate::ui::theme::ink;
use gpui::{AnyElement, ClipboardItem, Stateful};
use pr00fview_core::ports::git::{Commit, Compared, Entry, Group, History, Query};

/// Commits asked for at a time.
const PAGE: usize = 50;
/// Quiet time after the last key before a search runs.
const DEBOUNCE: Duration = Duration::from_millis(200);

#[derive(Default)]
pub(super) struct HistoryState {
    /// `None` until the first read answers.
    pub(super) read: Option<Result<History, String>>,
    missing: bool,
    /// Tells the newest list asked for from earlier ones.
    epoch: u64,
    loading: bool,
    /// The same for the commit being opened.
    opening: u64,
    /// Where the comparison being opened has to be shown.
    pub(super) goto: Option<super::git::Goto>,
    /// The change that was marked before a commit took the comparison.
    before: Option<Key>,
    /// The file whose versions are listed; `None` lists the commits of the branch.
    pub(super) file: Option<PathBuf>,
    /// The next list opens its newest version.
    open_newest: bool,
}

impl HistoryState {
    pub(super) fn cancel_opening(&mut self) {
        self.opening += 1;
        self.goto = None;
    }

    /// Tells the newest comparison asked for from earlier ones.
    pub(super) fn opening(&self) -> u64 {
        self.opening
    }
}

/// The commit the comparison shows.
pub(super) struct Opened {
    pub(super) commit: Commit,
    /// Which of `commit.parents` it is compared with.
    pub(super) parent: usize,
    /// Changed files outside the open folder.
    outside: usize,
    /// Set when it is a whole proposal, from the common base to its last commit.
    pub(super) pull: Option<String>,
    /// The one file of the commit on screen; `None` shows them all.
    only: Option<PathBuf>,
    /// How many files the commit changed, shown or not.
    files: usize,
}

impl Opened {
    pub(super) fn compared(&self) -> Compared {
        compared(&self.commit, self.parent)
    }

    pub(super) fn title(&self, files: usize) -> String {
        let short = short(&self.commit.sha);
        if let Some(file) = &self.only {
            let name = file.file_name().unwrap_or(file.as_os_str());
            let name = name.to_string_lossy();
            return localize!("{name} en {short}", "{name} at {short}");
        }
        let title = match &self.pull {
            Some(_) => localize!("PR · {files} archivos", "PR · {files} files"),
            None => localize!(
                "Commit {short} · {files} archivos",
                "Commit {short} · {files} files"
            ),
        };
        match self.outside {
            0 => title,
            n => localize!(
                "{title} · {n} fuera de esta carpeta",
                "{title} · {n} outside this folder"
            ),
        }
    }
}

fn compared(commit: &Commit, parent: usize) -> Compared {
    Compared {
        sha: commit.sha.clone(),
        parent: commit.parents.get(parent).cloned(),
    }
}

pub(super) fn short(sha: &str) -> String {
    sha.chars().take(8).collect()
}

/// What is known about the remote having it; `unconfirmed` when a push just failed to tell.
fn publication(commit: &Commit, unconfirmed: bool) -> (&'static str, u32) {
    match commit.published {
        true => (tr("Publicado", "Published"), ink::green()),
        false if unconfirmed => (
            tr("Publicación sin confirmar", "Publication not confirmed"),
            ink::amber(),
        ),
        false => (tr("Solo local", "Local only"), ink::amber()),
    }
}

pub(super) fn copy_button(id: &'static str, label: &str, text: String) -> Stateful<Div> {
    small_button(id, label.into(), true).on_click(move |_, _, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
    })
}

impl ReviewView {
    /// What the Git panel of this repository shows.
    pub(super) fn git_tab(&self) -> GitTab {
        let view = self.root.as_deref().map(settings::git_view);
        view.map_or_else(Default::default, |v| v.0)
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn history_tab(&self) -> bool {
        self.git_tab() == GitTab::History
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn show_history(&mut self, history: bool, cx: &mut Context<Self>) {
        let tab = if history {
            GitTab::History
        } else {
            GitTab::Changes
        };
        self.show_git_tab(tab, cx);
    }

    /// The switch between the changes, the history and the pull requests.
    pub(super) fn show_git_tab(&mut self, tab: GitTab, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        if tab == self.git_tab() {
            return;
        }
        let filter = settings::git_view(&root).1;
        self.choose_git_view(&root, tab, filter, cx);
        self.nav.git.history.cancel_opening();
        if tab == GitTab::Changes {
            let view = self.nav.git.view.as_ref();
            if view.is_some_and(|v| v.commit.is_some()) {
                self.drop_git_view(cx);
            }
            if let Some(before) = self.nav.git.history.before.take() {
                self.nav.git.selected = Some(before);
            }
            self.open_git(cx);
        } else {
            if self.git_view_shown() {
                self.refocus = true;
            }
            self.drop_git_view(cx);
            match tab {
                GitTab::History => self.load_history(false, cx),
                _ => self.load_pulls(false, cx),
            }
        }
        cx.notify();
    }

    fn history_query(&self, cx: &App) -> Query {
        let typed = self.nav.query(Field::HistoryFile, cx).trim();
        let typed = (!typed.is_empty()).then(|| PathBuf::from(typed));
        Query {
            text: self.nav.query(Field::History, cx).trim().to_owned(),
            path: self.nav.git.history.file.clone().or(typed),
            limit: PAGE,
            ..Query::default()
        }
    }

    /// A filter changed: the list starts again after a pause in the typing.
    pub(super) fn search_history(&mut self, cx: &mut Context<Self>) {
        let history = &mut self.nav.git.history;
        history.epoch += 1;
        history.open_newest = false;
        history.read = None;
        history.loading = true;
        let (ws, epoch) = (self.session.workspace(), history.epoch);
        let timer = cx.background_executor().timer(DEBOUNCE);
        cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |v, cx| {
                if v.session.workspace() == ws && v.nav.git.history.epoch == epoch {
                    v.load_history(false, cx);
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Reads the list again, or with `older` the page after what it shows.
    pub(super) fn load_history(&mut self, older: bool, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let mut query = self.history_query(cx);
        let history = &mut self.nav.git.history;
        let listed = history.read.as_ref().and_then(|r| r.as_ref().ok());
        if older {
            let Some(listed) = listed.filter(|_| !history.loading) else {
                return;
            };
            query.from = listed.tip.clone();
            query.skip = listed.commits.len();
        } else if let Some(listed) = listed {
            // What was on screen stays on screen.
            query.limit = listed.commits.len().max(PAGE);
        }
        history.epoch += 1;
        history.loading = true;
        let (ws, epoch) = (self.session.workspace(), history.epoch);
        let service = self.services.git.clone();
        let job = cx
            .background_executor()
            .spawn(async move { service.history(&root, &query) });
        cx.spawn(async move |this, cx| {
            let read = job.await;
            this.update(cx, |v, cx| {
                if v.session.workspace() == ws && v.nav.git.history.epoch == epoch {
                    v.history_loaded(older, read, cx);
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn history_loaded(&mut self, older: bool, read: io::Result<History>, cx: &mut Context<Self>) {
        // The commit on screen may have been published since it was opened.
        if let (Ok(page), Some(opened)) = (
            &read,
            self.nav
                .git
                .view
                .as_mut()
                .and_then(|v| v.commit.as_mut())
                .filter(|o| o.pull.is_none()),
        ) && let Some(now) = page.commits.iter().find(|c| c.sha == opened.commit.sha)
        {
            opened.commit = now.clone();
        }
        let history = &mut self.nav.git.history;
        history.loading = false;
        history.missing = read
            .as_ref()
            .is_err_and(|e| e.kind() == io::ErrorKind::Unsupported);
        history.read = Some(match (read, history.read.take()) {
            (Ok(mut page), Some(Ok(mut listed))) if older => {
                listed.commits.append(&mut page.commits);
                listed.more = page.more;
                Ok(listed)
            }
            (read, _) => read.map_err(|e| git_error(&e)),
        });
        if std::mem::take(&mut history.open_newest)
            && let Some(Ok(page)) = &history.read
            && let Some(newest) = page.commits.first().cloned()
        {
            self.leave_terminal(cx);
            self.open_commit(newest, 0, cx);
        }
        cx.notify();
    }

    /// Shows the files of `commit` compared with its parent number `parent`.
    pub(super) fn open_commit(&mut self, commit: Commit, parent: usize, cx: &mut Context<Self>) {
        let only = self.nav.git.history.file.clone();
        self.open_compared(commit, parent, None, only, cx);
    }

    /// Between the one file of the history and everything its commit changed.
    pub(super) fn show_whole_commit(&mut self, whole: bool, cx: &mut Context<Self>) {
        let view = self.nav.git.view.as_ref();
        let Some(opened) = view.and_then(|v| v.commit.as_ref()) else {
            return;
        };
        let (commit, parent) = (opened.commit.clone(), opened.parent);
        let only = self.nav.git.history.file.clone().filter(|_| !whole);
        self.open_compared(commit, parent, None, only, cx);
    }

    /// Back to the commits of the branch.
    pub(super) fn leave_file_history(&mut self, cx: &mut Context<Self>) {
        self.nav.git.history.file = None;
        self.nav.clear(Field::HistoryFile, cx);
        self.search_history(cx);
    }

    /// Like `open_commit`; `pull` names the proposal the comparison is of.
    pub(super) fn open_compared(
        &mut self,
        commit: Commit,
        parent: usize,
        pull: Option<String>,
        only: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.root.clone() else {
            return;
        };
        self.nav.git.history.open_newest = false;
        self.nav.git.history.cancel_opening();
        let (ws, ticket) = (self.session.workspace(), self.nav.git.history.opening);
        let tab = self.git_tab();
        let service = self.services.git.clone();
        let wanted = compared(&commit, parent);
        let job = cx
            .background_executor()
            .spawn(async move { service.commit_files(&root, &wanted) });
        cx.spawn(async move |this, cx| {
            let files = job.await;
            this.update(cx, |v, cx| {
                if v.session.workspace() != ws
                    || v.nav.git.history.opening != ticket
                    || v.git_tab() != tab
                {
                    return;
                }
                let files = match files {
                    Ok(files) => files,
                    Err(e) => {
                        let e = git_error(&e);
                        let text = localize!(
                            "No se pudo abrir el commit: {e}",
                            "Could not open the commit: {e}"
                        );
                        return v.fail(text, cx);
                    }
                };
                if v.nav.git.view.as_ref().is_none_or(|v| v.commit.is_none()) {
                    let selected = v.nav.git.selected.clone();
                    let changes = selected.filter(|k| k.0 != Group::Committed);
                    if changes.is_some() {
                        v.nav.git.history.before = changes;
                    }
                }
                let goto = v.nav.git.history.goto.take();
                v.drop_git_view(cx);
                v.nav.git.views += 1;
                let split = v.nav.git.one_column != Some(true);
                let mut view = GitView::new(split, v.nav.git.views);
                let wanted = |e: &Entry| {
                    only.as_ref()
                        .is_none_or(|f| e.path == *f || e.old_path.as_ref() == Some(f))
                };
                let total = files.entries.len();
                let entries = files.entries.into_iter().filter(wanted);
                view.sections = entries.map(Section::unread).collect();
                view.commit = Some(Opened {
                    files: total,
                    commit,
                    parent,
                    outside: files.outside,
                    pull,
                    only,
                });
                view.goto = goto;
                let empty = view.sections.is_empty();
                v.nav.git.view = Some(view);
                v.refocus = true;
                if !empty {
                    v.git_show(0, cx);
                    v.git_load_near(cx);
                }
                v.git_goto(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// «View commit»: the history, with that commit open.
    pub(super) fn view_commit(&mut self, sha: String, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        if self.nav.git.history.file.is_some() {
            self.leave_file_history(cx);
        }
        self.show_git_tab(GitTab::History, cx);
        self.leave_terminal(cx);
        self.nav.git.history.cancel_opening();
        let (ws, ticket) = (self.session.workspace(), self.nav.git.history.opening);
        let service = self.services.git.clone();
        let job = cx
            .background_executor()
            .spawn(async move { service.show(&root, &sha) });
        cx.spawn(async move |this, cx| {
            let commit = job.await;
            this.update(cx, |v, cx| {
                if v.session.workspace() != ws || v.nav.git.history.opening != ticket {
                    return;
                }
                match commit {
                    Ok(commit) => v.open_commit(commit, 0, cx),
                    Err(e) => {
                        let e = git_error(&e);
                        let text = localize!(
                            "No se pudo abrir el commit: {e}",
                            "Could not open the commit: {e}"
                        );
                        v.fail(text, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// The versions of one file, with the newest on screen.
    pub(super) fn file_history(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.nav.clear(Field::History, cx);
        self.nav.clear(Field::HistoryFile, cx);
        self.nav.git.history.file = Some(path);
        self.nav.panel = Some(Panel::Git);
        self.show_git_tab(GitTab::History, cx);
        self.search_history(cx);
        self.nav.git.history.open_newest = true;
    }

    pub(super) fn file_history_button(
        &self,
        at: usize,
        entry: &Entry,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let path = entry.path.clone();
        tool_button(
            ("git-file-history", at),
            Icon::History,
            tr("Historial", "History"),
            ink::white(),
            true,
        )
        .on_click(cx.listener(move |v, _, _, cx| v.file_history(path.clone(), cx)))
    }

    pub(super) fn git_tabs(&self, cx: &mut Context<Self>) -> Div {
        let shown = self.git_tab();
        let tab = |id: &'static str, label: String, wanted: GitTab, cx: &mut Context<Self>| {
            let on = wanted == shown;
            div()
                .id(id)
                .py(zpx(4.))
                .border_b_2()
                .border_color(rgba(0))
                .text_size(zpx(12.))
                .text_color(rgb(if on { ink::white() } else { ink::muted() }))
                .when(on, |el| el.border_color(rgb(ink::blue())))
                .cursor_pointer()
                .hover(|s| s.text_color(rgb(ink::white())))
                .child(label)
                .on_click(cx.listener(move |v, _, _, cx| v.show_git_tab(wanted, cx)))
        };
        // A partly staged file is listed twice and counted once.
        let entries = &self.nav.git.status.entries;
        let files: std::collections::HashSet<_> = entries.iter().map(|e| &e.path).collect();
        let changes = match files.len() {
            0 => tr("Cambios", "Changes").to_string(),
            n => localize!("Cambios {n}", "Changes {n}"),
        };
        row()
            .flex_none()
            .px(zpx(12.))
            .mb(zpx(8.))
            .gap(zpx(16.))
            .border_b_1()
            .border_color(rgb(ink::line()))
            .child(tab("tab-changes", changes, GitTab::Changes, cx))
            .child(tab(
                "tab-history",
                tr("Historial", "History").into(),
                GitTab::History,
                cx,
            ))
            .child(tab("tab-pulls", "PRs".into(), GitTab::Pulls, cx))
    }

    pub(super) fn history_list(&self, cx: &mut Context<Self>) -> Div {
        let history = &self.nav.git.history;
        let listed = history.read.as_ref().and_then(|r| r.as_ref().ok());
        let filtered = self.history_query(cx)
            != Query {
                limit: PAGE,
                ..Query::default()
            };
        let message = match &history.read {
            _ if history.missing => Some(git_missing_text().to_string()),
            None => Some(tr("Consultando Git…", "Checking Git…").to_string()),
            Some(Err(e)) => Some(localize!(
                "No se pudo leer Git: {e}",
                "Could not read Git: {e}"
            )),
            Some(Ok(page)) if !page.commits.is_empty() => None,
            Some(Ok(_))
                if history.file.is_some() && self.nav.query(Field::History, cx).is_empty() =>
            {
                Some(tr("Este archivo no tiene commits", "This file has no commits").to_string())
            }
            Some(Ok(_)) if filtered => {
                Some(tr("Ningún commit coincide", "No commit matches").to_string())
            }
            Some(Ok(_)) => Some(tr("Todavía no hay commits", "No commits yet").to_string()),
        };
        let branch = listed.map(|page| {
            let head = || tr("HEAD separado", "Detached HEAD").into();
            page.branch.clone().unwrap_or_else(head)
        });
        let rows: Vec<AnyElement> = listed
            .map(|page| {
                let commits = page.commits.iter().enumerate();
                commits.map(|(i, c)| self.commit_row(i, c, cx)).collect()
            })
            .unwrap_or_default();
        let more = listed.is_some_and(|page| page.more);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .children(
                history
                    .file
                    .as_ref()
                    .map(|file| self.file_heading(file, cx)),
            )
            .when_some(branch, |el, branch| {
                el.child(
                    row()
                        .flex_none()
                        .px(zpx(12.))
                        .pb(zpx(6.))
                        .gap(zpx(8.))
                        .child(icon(Icon::Git, ink::muted()))
                        .child(div().truncate().font_family(self.mono).child(branch)),
                )
            })
            .child(
                row()
                    .flex_none()
                    .px(zpx(10.))
                    .pb(zpx(4.))
                    .child(self.search_box(
                        Field::History,
                        tr("Mensaje, autor o SHA", "Message, author or SHA"),
                        cx,
                    )),
            )
            .when(history.file.is_none(), |el| {
                el.child(
                    row()
                        .flex_none()
                        .px(zpx(10.))
                        .pb(zpx(4.))
                        .child(self.search_box(
                            Field::HistoryFile,
                            tr("Archivo o carpeta", "File or folder"),
                            cx,
                        )),
                )
            })
            .child(
                div()
                    .id("git-history")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .when_some(message, |el, message| {
                        el.child(
                            div()
                                .px(zpx(12.))
                                .py(zpx(6.))
                                .text_color(rgb(ink::muted()))
                                .child(message),
                        )
                    })
                    .when(history.missing, |el| {
                        el.child(self.init_git_button(self.root.clone(), cx))
                    })
                    .children(rows)
                    .when(more, |el| {
                        let label = match history.loading {
                            true => tr("Cargando…", "Loading…"),
                            false => tr("Cargar más", "Load more"),
                        };
                        let button = small_button("history-more", label.into(), !history.loading);
                        el.child(row().flex_none().px(zpx(12.)).py(zpx(6.)).child(
                            button.on_click(cx.listener(|v, _, _, cx| v.load_history(true, cx))),
                        ))
                    }),
            )
    }

    /// The file whose versions are listed, and the way back to every commit.
    fn file_heading(&self, file: &Path, cx: &mut Context<Self>) -> Div {
        row()
            .flex_none()
            .px(zpx(12.))
            .pb(zpx(8.))
            .gap(zpx(8.))
            .child(file_icon(file))
            .child(widgets::path_line(file).flex_1())
            .child(
                tool_button(
                    "history-all",
                    Icon::Close,
                    tr("Todos", "All commits"),
                    ink::white(),
                    true,
                )
                .on_click(cx.listener(|v, _, _, cx| v.leave_file_history(cx))),
            )
    }

    fn commit_row(&self, at: usize, commit: &Commit, cx: &mut Context<Self>) -> AnyElement {
        let view = self.nav.git.view.as_ref();
        let open = view
            .and_then(|v| v.commit.as_ref())
            .is_some_and(|o| o.commit.sha == commit.sha);
        let unconfirmed = self.nav.git.unconfirmed
            && self.nav.git.status.revision.head.as_ref() == Some(&commit.sha);
        let (state, color) = publication(commit, unconfirmed);
        let detail = format!(
            "{} · {} · {}",
            commit.author,
            commit.date,
            short(&commit.sha)
        );
        let wanted = commit.clone();
        div()
            .id(("commit", at))
            .flex()
            .flex_col()
            .flex_none()
            .overflow_hidden()
            .px(zpx(12.))
            .py(zpx(4.))
            .cursor_pointer()
            .when(open, |el| el.bg(rgb(ink::selected())))
            .hover(|s| s.bg(rgb(ink::selected())))
            .child(div().truncate().child(commit.subject.clone()))
            .child(
                row()
                    .gap(zpx(8.))
                    .text_size(zpx(12.))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_color(rgb(ink::muted()))
                            .child(detail),
                    )
                    .child(div().flex_none().text_color(rgb(color)).child(state)),
            )
            .on_click(cx.listener(move |v, _, _, cx| {
                v.leave_terminal(cx);
                v.open_commit(wanted.clone(), 0, cx);
            }))
            .into_any_element()
    }

    /// Under the toolbar of a commit: what it is, the parent compared and its links.
    pub(super) fn commit_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let view = self.nav.git.view.as_ref()?;
        let opened = view.commit.as_ref()?;
        let commit = &opened.commit;
        if let Some(label) = &opened.pull {
            let from = commit.parents.first().map(|p| short(p)).unwrap_or_default();
            let to = short(&commit.sha);
            let text = localize!(
                "Desde la base común {from} hasta {to}",
                "From the common base {from} to {to}"
            );
            return Some(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(zpx(3.))
                    .px(zpx(14.))
                    .py(zpx(6.))
                    .border_b_1()
                    .border_color(rgb(ink::line()))
                    .text_size(zpx(12.))
                    .child(div().truncate().child(label.clone()))
                    .child(div().truncate().text_color(rgb(ink::muted())).child(text)),
            );
        }
        let unconfirmed = self.nav.git.unconfirmed
            && self.nav.git.status.revision.head.as_ref() == Some(&commit.sha);
        let (state, color) = publication(commit, unconfirmed);
        let parents = commit.parents.len();
        let next = (parents > 1).then(|| {
            let number = opened.parent + 1;
            let parent = short(&commit.parents[opened.parent]);
            let label = localize!(
                "Padre {number} de {parents}: {parent} · Cambiar",
                "Parent {number} of {parents}: {parent} · Change"
            );
            let (commit, next) = (commit.clone(), number % parents);
            small_button("git-parent", label, true)
                .on_click(cx.listener(move |v, _, _, cx| v.open_commit(commit.clone(), next, cx)))
        });
        let link = commit.link.clone().map(|link| {
            let opened = link.clone();
            row()
                .gap(zpx(8.))
                .child(
                    small_button(
                        "history-open",
                        tr("Abrir en el navegador", "Open in browser").into(),
                        true,
                    )
                    .on_click(move |_, _, cx| cx.open_url(&opened)),
                )
                .child(copy_button(
                    "history-link",
                    tr("Copiar enlace", "Copy link"),
                    link,
                ))
        });
        let scope = self.nav.git.history.file.is_some().then(|| {
            let whole = opened.only.is_none();
            let (drawing, label) = match whole {
                true => (
                    Icon::File,
                    tr("Solo este archivo", "Only this file").to_string(),
                ),
                false => {
                    let n = opened.files;
                    let label = match n {
                        1 => tr("Commit completo", "Whole commit").to_string(),
                        _ => {
                            localize!("Commit completo ({n} archivos)", "Whole commit ({n} files)")
                        }
                    };
                    (Icon::Files, label)
                }
            };
            tool_button("git-scope", drawing, &label, ink::white(), true)
                .on_click(cx.listener(move |v, _, _, cx| v.show_whole_commit(!whole, cx)))
        });
        let detail = format!("{} · {} · {}", commit.author, commit.date, commit.sha);
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(zpx(3.))
                .px(zpx(14.))
                .py(zpx(6.))
                .border_b_1()
                .border_color(rgb(ink::line()))
                .text_size(zpx(12.))
                .child(div().truncate().child(commit.subject.clone()))
                .child(div().truncate().text_color(rgb(ink::muted())).child(detail))
                .child(
                    row()
                        .gap(zpx(8.))
                        .child(div().text_color(rgb(color)).child(state))
                        .children(next)
                        .children(scope)
                        .child(div().flex_1())
                        .child(copy_button(
                            "history-sha",
                            tr("Copiar SHA", "Copy SHA"),
                            commit.sha.clone(),
                        ))
                        .children(link),
                )
                .when(view.sections.is_empty(), |el| {
                    el.child(div().text_color(rgb(ink::muted())).child(tr(
                        "No cambia archivos de esta carpeta respecto de ese padre",
                        "No file of this folder differs from that parent",
                    )))
                }),
        )
    }
}
