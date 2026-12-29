//! Choosing what goes into a commit and making it. Every write is checked by the `GitWrite`
//! port against what the list shows, and runs off the UI thread.
use super::*;
use crate::ui::theme::ink;
use gpui::{AnyElement, ClipboardItem, Stateful};
use pr00fview_core::ports::git::{Block, Entry, Group, Upstream, WriteError};

enum Write {
    Stage(Vec<Entry>),
    Unstage(Vec<Entry>),
    StageBlock(Entry, Block),
    UnstageBlock(Entry, Block),
    Commit(String),
}

pub(super) fn why(error: WriteError) -> String {
    match error {
        WriteError::Changed => tr(
            "el repositorio cambió; revisá la selección de nuevo",
            "the repository changed; review the selection again",
        )
        .into(),
        WriteError::Unfinished => tr(
            "hay un merge, rebase o conflicto sin terminar",
            "a merge, rebase or conflict is not finished",
        )
        .into(),
        WriteError::NothingStaged => tr("no hay nada preparado", "nothing is staged").into(),
        WriteError::EmptyMessage => {
            tr("falta el mensaje del commit", "the commit needs a message").into()
        }
        WriteError::Git(said) => said,
        WriteError::SeveralAddresses => tr(
            "el remoto tiene varias direcciones de envío; publicá desde una terminal",
            "the remote has several push addresses; publish from a terminal",
        )
        .into(),
        WriteError::NoRemote => tr("no hay un remoto", "there is no remote").into(),
        WriteError::Detached => tr("no hay una rama activa", "no branch is checked out").into(),
        WriteError::Rejected(said) => localize!(
            "el remoto lo rechazó: {said}",
            "the remote refused it: {said}"
        ),
        WriteError::Unconfirmed(said) => localize!(
            "no se pudo confirmar la publicación: {said}",
            "the publication could not be confirmed: {said}"
        ),
    }
}

impl ReviewView {
    /// The control of block `n` of section `at`: takes it out of a staged change and puts
    /// it into the others.
    pub(super) fn toggle_block(&mut self, at: usize, n: usize, cx: &mut Context<Self>) {
        let Some((entry, block)) = self.git_block(at, n) else {
            return;
        };
        match entry.group {
            Group::Staged => self.write_git(Write::UnstageBlock(entry, block), cx),
            _ => self.write_git(Write::StageBlock(entry, block), cx),
        }
    }

    /// Part of the file's changes is staged and part is not.
    pub(super) fn partially_staged(&self, entry: &Entry) -> bool {
        let entries = &self.nav.git.status.entries;
        let listed = |group| {
            entries
                .iter()
                .any(|e| e.group == group && e.path == entry.path)
        };
        listed(Group::Staged) && listed(Group::Unstaged)
    }

    /// The checkbox of a row: staged files are taken out, the others put in.
    pub(super) fn toggle_staged(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(entry) = self.nav.git.status.entries.get(at).cloned() else {
            return;
        };
        match entry.group {
            Group::Staged => self.write_git(Write::Unstage(vec![entry]), cx),
            Group::Unstaged | Group::Untracked => self.write_git(Write::Stage(vec![entry]), cx),
            Group::Conflict | Group::Committed => {}
        }
    }

    fn toggle_group(&mut self, group: Group, cx: &mut Context<Self>) {
        let of_group = |e: &&Entry| e.group == group;
        let entries = self.nav.git.status.entries.iter().filter(of_group);
        let entries: Vec<Entry> = entries.cloned().collect();
        match group {
            Group::Staged => self.write_git(Write::Unstage(entries), cx),
            _ => self.write_git(Write::Stage(entries), cx),
        }
    }

    /// Everything the index takes, also what is outside the open folder.
    fn staged_count(&self) -> usize {
        let status = &self.nav.git.status;
        let listed = status.entries.iter().filter(|e| e.group == Group::Staged);
        listed.count() + status.outside.len()
    }

    pub(super) fn commit_and_publish(&mut self, cx: &mut Context<Self>) {
        self.commit_staged(cx);
        // Only when the commit is really on its way.
        self.nav.git.publish_next = self.nav.git.writing;
    }

    /// The second half of «commit and publish», once the list shows the new commit.
    pub(super) fn publish_pending(&mut self, cx: &mut Context<Self>) {
        let git = &mut self.nav.git;
        // A read that lands while the commit is still running decides nothing.
        if git.committed.is_none() || !std::mem::take(&mut git.publish_next) {
            return;
        }
        if git.committed == git.status.revision.head {
            self.publish(cx);
        }
    }

    /// Sends the shown commit; the working files are not involved, so nothing else waits.
    pub(super) fn publish(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let git = &mut self.nav.git;
        if git.publishing || git.writing || git.status.upstream.is_none() {
            return;
        }
        git.publishing = true;
        git.unconfirmed = false;
        let seen = git.status.clone();
        let service = self.services.git_write.clone();
        let ws = self.session.workspace();
        let job = cx
            .background_executor()
            .spawn(async move { (service.publish(&root, &seen), seen.upstream) });
        cx.spawn(async move |this, cx| {
            let (done, upstream) = job.await;
            this.update(cx, |v, cx| {
                v.nav.git.publishing = false;
                if v.session.workspace() != ws {
                    return;
                }
                match done {
                    Ok(()) => {
                        let to = upstream.map(|u| destination(&u)).unwrap_or_default();
                        let text = localize!("Publicado en {to}", "Published to {to}");
                        v.announce(text, false, cx);
                    }
                    Err(error) => {
                        v.nav.git.unconfirmed = matches!(error, WriteError::Unconfirmed(_));
                        let why = why(error);
                        let text = localize!("No se publicó: {why}", "Not published: {why}");
                        v.fail(text, cx);
                    }
                }
                v.load_changes(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn commit_staged(&mut self, cx: &mut Context<Self>) {
        // The message box may still have the keyboard with another worktree on screen.
        if self.other_tree().is_some() {
            return;
        }
        let message = self.nav.query(Field::Commit, cx).trim().to_string();
        if !message.is_empty() && self.staged_count() > 0 {
            self.write_git(Write::Commit(message), cx);
        }
    }

    /// The path, among those being staged, whose draft is not saved.
    fn unsaved_among(&self, entries: &[Entry], cx: &App) -> Option<PathBuf> {
        let root = self.root.as_ref()?;
        let draft = self.editor.as_ref().filter(|_| self.draft_modified(cx))?;
        let path = draft.path.strip_prefix(root).ok()?;
        entries
            .iter()
            .any(|e| e.path == path)
            .then(|| path.to_owned())
    }

    fn write_git(&mut self, write: Write, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        if self.nav.git.writing || self.discard.is_some() {
            return;
        }
        let staging = match &write {
            Write::Stage(entries) => entries.as_slice(),
            Write::StageBlock(entry, _) => std::slice::from_ref(entry),
            _ => &[],
        };
        if let Some(path) = self.unsaved_among(staging, cx) {
            let path = path.display().to_string();
            let text = localize!(
                "Guardá {path} antes de prepararlo",
                "Save {path} before staging it"
            );
            return self.fail(text, cx);
        }
        // Like a save: nothing else writes, opens or verifies meanwhile.
        if !self.activity.start(Activity::Saving) {
            let text = tr(
                "Esperá a que termine el guardado o la verificación",
                "Wait for the save or verification to finish",
            );
            return self.fail(text.into(), cx);
        }
        self.nav.git.writing = true;
        self.nav.git.committed = None;
        // A read still on its way must not replace what is being written from.
        self.nav.git.epoch += 1;
        let seen = self.nav.git.status.clone();
        let service = self.services.git_write.clone();
        let ws = self.session.workspace();
        let commits = matches!(write, Write::Commit(_));
        let job = cx.background_executor().spawn(async move {
            match write {
                Write::Stage(entries) => service.stage(&root, &seen, &entries).map(|()| None),
                Write::Unstage(entries) => service.unstage(&root, &seen, &entries).map(|()| None),
                Write::StageBlock(entry, block) => service
                    .stage_block(&root, &seen, &entry, &block)
                    .map(|()| None),
                Write::UnstageBlock(entry, block) => service
                    .unstage_block(&root, &seen, &entry, &block)
                    .map(|()| None),
                Write::Commit(message) => service.commit(&root, &seen, &message).map(Some),
            }
        });
        cx.spawn(async move |this, cx| {
            let done = job.await;
            this.update(cx, |v, cx| {
                v.activity = Activity::Idle;
                if v.session.workspace() != ws {
                    v.nav.git.writing = false;
                    return;
                }
                match done {
                    Ok(Some(sha)) => {
                        v.nav.clear(Field::Commit, cx);
                        let short: String = sha.chars().take(8).collect();
                        v.nav.git.committed = Some(sha);
                        let text = localize!("Commit {short} creado", "Committed {short}");
                        v.announce(text, false, cx);
                    }
                    Ok(None) => {}
                    Err(error) => {
                        v.nav.git.publish_next = false;
                        let why = why(error);
                        let text = localize!("Git no lo hizo: {why}", "Git did not do it: {why}");
                        v.fail(text, cx);
                    }
                }
                // Hooks may rewrite files.
                if commits {
                    v.recheck_disk(cx);
                }
                v.load_changes(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn stage_box(
        &self,
        at: usize,
        entry: &Entry,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let staged = entry.group == Group::Staged;
        let partial = self.partially_staged(entry);
        let offered = entry.group != Group::Conflict;
        div()
            .id(("stage", at))
            .flex_none()
            .size(zpx(14.))
            .rounded(zpx(3.))
            .when(offered, |el| {
                el.border_1().border_color(rgb(if staged || partial {
                    ink::blue()
                } else {
                    ink::muted()
                }))
            })
            .when(staged, |el| el.bg(rgb(ink::blue())))
            .flex()
            .items_center()
            .justify_center()
            .text_size(zpx(11.))
            .text_color(rgb(ink::white()))
            // A dash on both rows of a file that is only partly staged.
            .when(staged || partial, |el| {
                el.child(if partial { "−" } else { "✓" })
            })
            .on_click(cx.listener(move |v, _, _, cx| {
                // Choosing does not open the comparison.
                cx.stop_propagation();
                v.toggle_staged(at, cx);
            }))
    }

    pub(super) fn stage_all(&self, group: Group, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let (id, label) = match group {
            Group::Staged => ("unstage-all", tr("Quitar todos", "Unstage all")),
            Group::Unstaged => ("stage-unstaged", tr("Preparar todos", "Stage all")),
            Group::Untracked => ("stage-new", tr("Preparar todos", "Stage all")),
            Group::Conflict | Group::Committed => return None,
        };
        let button = small_button(id, label.into(), !self.nav.git.writing);
        Some(button.on_click(cx.listener(move |v, _, _, cx| v.toggle_group(group, cx))))
    }

    /// What can be done next, below the list: the message while there is something to
    /// commit, then sending it to the remote and proposing it.
    pub(super) fn commit_form(&self, cx: &mut Context<Self>) -> Option<Div> {
        let git = &self.nav.git;
        if !matches!(git.read, Some(Ok(()))) {
            return None;
        }
        let status = &git.status;
        let dirty = !status.entries.is_empty() || !status.outside.is_empty();
        let next = next_step(dirty, status.upstream.as_ref().map(|u| u.ahead));
        // Nothing to commit, send or report leaves no empty strip.
        if !dirty && status.upstream.is_none() && git.committed.is_none() {
            return None;
        }
        Some(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap(zpx(6.))
                .px(zpx(10.))
                .py(zpx(8.))
                .border_t_1()
                .border_color(rgb(ink::line()))
                .when_some(git.committed.clone(), |el, sha| {
                    el.child(self.committed_line(sha, cx))
                })
                .when(dirty, |el| el.children(self.composer(cx)))
                .children(self.publication(next, cx))
                .when(status.upstream.is_some(), |el| {
                    let primary = next == NextStep::CreatePull;
                    let button = wide_button(
                        "create-pr",
                        tr("Crear PR", "Create PR").into(),
                        true,
                        primary,
                    );
                    el.child(button.on_click(cx.listener(|v, _, _, cx| v.open_pull_form(cx))))
                }),
        )
    }

    /// The message and the buttons that commit it.
    fn composer(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let git = &self.nav.git;
        let input = self.nav.field(Field::Commit);
        let empty = input.read(cx).text().trim().is_empty();
        let focus = input.focus_handle(cx);
        let count = self.staged_count();
        let ready = count > 0 && !empty && !git.writing;
        let mut out = Vec::new();
        if !git.status.outside.is_empty() {
            let paths: Vec<String> = git
                .status
                .outside
                .iter()
                .map(|p| p.display().to_string())
                .collect();
            let paths = paths.join(", ");
            out.push(
                div()
                    .text_size(zpx(12.))
                    .text_color(rgb(ink::amber()))
                    .child(localize!(
                        "También entran, fuera de esta carpeta: {paths}",
                        "Also committed, outside this folder: {paths}"
                    ))
                    .into_any_element(),
            );
        }
        out.push(
            div()
                .id("commit-message")
                .relative()
                .h(zpx(30.))
                .px(zpx(8.))
                .py(zpx(4.))
                .line_height(zpx(20.))
                .overflow_hidden()
                .border_1()
                .border_color(rgb(ink::border()))
                .rounded(zpx(4.))
                .bg(rgb(ink::page()))
                .cursor_text()
                .on_mouse_down(MouseButton::Left, move |_, w, cx| w.focus(&focus, cx))
                .when(input.read(cx).text().is_empty(), |el| {
                    el.child(
                        div()
                            .absolute()
                            .left(zpx(10.))
                            .text_color(rgb(ink::muted()))
                            .text_size(zpx(12.))
                            .child(tr("Mensaje del commit…", "Commit message…")),
                    )
                })
                .child(input.clone())
                .into_any_element(),
        );
        if count == 0 {
            out.push(
                div()
                    .text_size(zpx(12.))
                    .text_color(rgb(ink::muted()))
                    .child(tr(
                        "Prepará archivos para hacer el commit",
                        "Stage files to commit",
                    ))
                    .into_any_element(),
            );
        }
        let commit = wide_button("commit", commit_label(count), ready, true)
            .on_click(cx.listener(|v, _, _, cx| v.commit_staged(cx)));
        out.push(commit.into_any_element());
        if git.status.upstream.is_some() {
            let both = wide_button(
                "commit-publish",
                tr("Commit y publicar", "Commit and publish").into(),
                ready && !git.publishing,
                false,
            )
            .on_click(cx.listener(|v, _, _, cx| v.commit_and_publish(cx)));
            out.push(both.into_any_element());
        }
        out
    }

    /// The commit just made, with what can be done with it.
    fn committed_line(&self, sha: String, cx: &mut Context<Self>) -> Div {
        let short: String = sha.chars().take(8).collect();
        let viewed = sha.clone();
        row()
            .flex_wrap()
            .gap(zpx(8.))
            .text_size(zpx(12.))
            .text_color(rgb(ink::green()))
            .child(localize!("Commit {short} creado", "Committed {short}"))
            .child(div().flex_1())
            .child(
                small_button("view-commit", tr("Ver commit", "View commit").into(), true)
                    .on_click(cx.listener(move |v, _, _, cx| v.view_commit(viewed.clone(), cx))),
            )
            .child(
                small_button("copy-sha", tr("Copiar SHA", "Copy SHA").into(), true).on_click(
                    cx.listener(move |_, _, _, cx| {
                        let item = ClipboardItem::new_string(sha.clone());
                        cx.write_to_clipboard(item);
                    }),
                ),
            )
    }

    /// Where the branch goes and whether its last commit is there.
    fn publication(&self, next: NextStep, cx: &mut Context<Self>) -> Option<Div> {
        let git = &self.nav.git;
        let head = git.status.revision.head.clone()?;
        let short: String = head.chars().take(8).collect();
        let column = div().flex().flex_col().gap(zpx(6.)).text_size(zpx(12.));
        let Some(upstream) = &git.status.upstream else {
            let text = tr(
                "Sin remoto: el commit queda solo local",
                "No remote: the commit stays local",
            );
            return git
                .committed
                .is_some()
                .then(|| column.text_color(rgb(ink::muted())).child(text));
        };
        let to = destination(upstream);
        if upstream.ahead == Some(0) {
            let link = upstream
                .web
                .as_ref()
                .map(|web| format!("{web}/commit/{head}"));
            return Some(
                column
                    .child(div().text_color(rgb(ink::green())).child(localize!(
                        "{short} está publicado en {to}",
                        "{short} is published on {to}"
                    )))
                    .when_some(link, |el, link| {
                        let opened = link.clone();
                        el.child(
                            row()
                                .gap(zpx(6.))
                                .child(
                                    link_button(
                                        "open-commit",
                                        "↗",
                                        tr("Abrir en el navegador", "Open in browser"),
                                    )
                                    .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&opened))),
                                )
                                .child(
                                    link_button("copy-link", "⧉", tr("Copiar enlace", "Copy link"))
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            let item = ClipboardItem::new_string(link.clone());
                                            cx.write_to_clipboard(item);
                                        })),
                                ),
                        )
                    }),
            );
        }
        let label = match (git.publishing, upstream.ahead) {
            (true, _) => tr("Publicando…", "Publishing…").to_string(),
            (false, Some(1)) => {
                localize!("Publicar 1 commit en {to}", "Publish 1 commit to {to}")
            }
            (false, Some(n)) => {
                localize!(
                    "Publicar {n} commits en {to}",
                    "Publish {n} commits to {to}"
                )
            }
            (false, None) => localize!("Publicar rama en {to}", "Publish branch to {to}"),
        };
        let button = wide_button(
            "publish",
            label,
            !git.publishing && !git.writing,
            next == NextStep::Publish,
        );
        Some(
            column
                .when(git.unconfirmed, |el| {
                    el.child(
                        div()
                            .text_color(rgb(ink::amber()))
                            .child(tr("Publicación sin confirmar", "Publication not confirmed")),
                    )
                })
                .child(button.on_click(cx.listener(|v, _, _, cx| v.publish(cx)))),
        )
    }
}

/// The action that moves the work forward, given the files and the remote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NextStep {
    Commit,
    Publish,
    CreatePull,
    Nothing,
}

/// `ahead` is `None` without a remote branch to send to, and `Some(None)` while the remote
/// has never had this branch.
fn next_step(dirty: bool, ahead: Option<Option<u32>>) -> NextStep {
    match ahead {
        _ if dirty => NextStep::Commit,
        None => NextStep::Nothing,
        Some(Some(0)) => NextStep::CreatePull,
        Some(_) => NextStep::Publish,
    }
}

fn commit_label(count: usize) -> String {
    match count {
        0 => "Commit".into(),
        1 => tr("Commit de 1 archivo", "Commit 1 file").into(),
        n => localize!("Commit de {n} archivos", "Commit {n} files"),
    }
}

/// A button across the panel; the primary one is the step that comes next.
pub(super) fn wide_button(
    id: &'static str,
    label: String,
    enabled: bool,
    primary: bool,
) -> Stateful<Div> {
    small_button(id, label, enabled)
        // A long branch name wraps inside the panel instead of running past both sides.
        .min_w_0()
        .text_center()
        .py(zpx(3.))
        .text_size(zpx(12.))
        .when(primary && enabled, |el| {
            el.bg(rgb(ink::blue()))
                .border_color(rgb(ink::blue()))
                // Dark on the blue of a dark theme, light on that of a light one.
                .text_color(rgb(ink::page()))
                .hover(|s| s.bg(rgb(ink::blue())).opacity(0.85))
        })
}

/// One of the two equal halves under a published commit: filled and quiet, no outline.
fn link_button(id: &'static str, icon: &'static str, label: &'static str) -> Stateful<Div> {
    row()
        .id(id)
        .flex_1()
        .min_w_0()
        .justify_center()
        .gap(zpx(6.))
        .px(zpx(8.))
        .py(zpx(4.))
        .rounded(zpx(6.))
        .bg(rgb(ink::selected()))
        .text_size(zpx(11.))
        .text_color(rgb(ink::text()))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(ink::active())).text_color(rgb(ink::white())))
        .child(div().text_color(rgb(ink::muted())).child(icon))
        .child(div().truncate().child(label))
}

fn destination(upstream: &Upstream) -> String {
    format!("{}/{}", upstream.remote, upstream.branch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_files_make_committing_the_next_step() {
        assert_eq!(next_step(true, None), NextStep::Commit);
        assert_eq!(next_step(true, Some(Some(2))), NextStep::Commit);
    }

    #[test]
    fn a_clean_tree_publishes_what_the_remote_lacks_and_then_proposes_it() {
        assert_eq!(next_step(false, Some(Some(2))), NextStep::Publish);
        assert_eq!(next_step(false, Some(None)), NextStep::Publish);
        assert_eq!(next_step(false, Some(Some(0))), NextStep::CreatePull);
        assert_eq!(next_step(false, None), NextStep::Nothing);
    }

    #[test]
    fn the_commit_button_says_how_many_files_it_takes() {
        assert_eq!(commit_label(0), "Commit");
        assert_eq!(commit_label(1), "Commit de 1 archivo");
        assert_eq!(commit_label(3), "Commit de 3 archivos");
    }
}
