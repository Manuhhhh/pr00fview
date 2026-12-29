//! Pull requests in the Git panel: the list of the repository and the form that creates one.
//! Everything goes through the Git and provider ports off the UI thread; an answer for an
//! earlier question, or for another workspace, is dropped.
use super::super::settings::{self, GitTab};
use super::commit::why;
use super::commit::wide_button;
use super::feedback::Feedback;
use super::git::Goto;
use super::history::copy_button;
use super::*;
use crate::ui::theme::ink;
use gpui::{AnyElement, Stateful};
use pr00fview_core::application::pull_request::{
    PrepareError, Preview, Request, SubmitError, Submitted, prepare, submit,
};
use pr00fview_core::ports::git::Commit;
use pr00fview_core::ports::pull_request::{PrError, PrFilter, PrState, PullRequest, Repository};
use std::time::Instant;

/// Requests asked for at a time.
const STEP: usize = 30;
/// Quiet time after the last key before the preview is prepared for another base.
const DEBOUNCE: Duration = Duration::from_millis(500);

/// The last list that arrived, kept while a newer one cannot be read.
pub(super) struct Listed {
    pub(super) repository: Repository,
    pub(super) pulls: Vec<PullRequest>,
    more: bool,
    at: Instant,
}

#[derive(Default)]
pub(super) struct Form {
    /// `None` until the first preparation answers.
    pub(super) preview: Option<Result<Preview, PrepareError>>,
    preparing: bool,
    /// The base the newest preparation was asked for.
    asked: String,
    draft: bool,
    /// A branch is being made or references updated.
    busy: bool,
    /// Why the last action did not happen; the form stays to be retried.
    failed: Option<String>,
}

#[derive(Default)]
pub(super) struct PullsState {
    pub(super) filter: PrFilter,
    limit: usize,
    pub(super) listed: Option<Listed>,
    /// The last list of each filter that is not the chosen one.
    others: Vec<(PrFilter, Listed)>,
    /// The other filters were already asked for.
    read_ahead: bool,
    pub(super) error: Option<PrError>,
    loading: bool,
    /// Tells the newest list asked for from earlier ones.
    epoch: u64,
    pub(super) form: Option<Form>,
    /// The same for the preview of the form.
    form_epoch: u64,
    submitting: bool,
    /// The request just created, or found open.
    pub(super) done: Option<PullRequest>,
    /// The request whose details are open.
    pub(super) selected: Option<u64>,
    /// Why the files of the selected request cannot be shown.
    unavailable: Option<String>,
    /// What GitHub says about the selected request.
    pub(super) feedback: Option<Feedback>,
    pub(super) feedback_epoch: u64,
}

pub(super) fn pr_why(error: &PrError) -> String {
    match error {
        PrError::Unsupported => tr(
            "esta rama no se publica en un repositorio de GitHub (los forks todavía no)",
            "this branch does not publish to a GitHub repository (forks are not done yet)",
        )
        .into(),
        PrError::NotInstalled => tr(
            "falta GitHub CLI: instalá `gh` y ejecutá `gh auth login`",
            "GitHub CLI is missing: install `gh` and run `gh auth login`",
        )
        .into(),
        PrError::SignedOut => tr(
            "GitHub CLI no tiene una sesión válida: ejecutá `gh auth login` en una terminal",
            "GitHub CLI has no valid session: run `gh auth login` in a terminal",
        )
        .into(),
        PrError::TimedOut => tr(
            "GitHub no respondió a tiempo",
            "GitHub did not answer in time",
        )
        .into(),
        PrError::Failed(said) => said.clone(),
    }
}

fn prepare_why(error: &PrepareError) -> String {
    match error {
        PrepareError::Read(said) => said.clone(),
        PrepareError::Detached => tr("no hay una rama activa", "no branch is checked out").into(),
        PrepareError::NoCommits => tr("todavía no hay commits", "there are no commits yet").into(),
        PrepareError::Provider(error) => pr_why(error),
    }
}

fn submit_why(error: SubmitError) -> String {
    match error {
        SubmitError::SameBranch => tr(
            "el origen y el destino son la misma rama",
            "the source and the target are the same branch",
        )
        .into(),
        SubmitError::NoTitle => tr("falta el título", "the title is missing").into(),
        SubmitError::NoBase => tr(
            "la rama de destino no está en el remoto; no se publicó nada",
            "the target branch is not on the remote; nothing was published",
        )
        .into(),
        SubmitError::Publish(error) => {
            let why = why(error);
            localize!(
                "no se publicó la rama: {why}",
                "the branch was not published: {why}"
            )
        }
        SubmitError::Provider(error) => {
            let why = pr_why(&error);
            localize!(
                "la rama está publicada, pero no se encontró el PR: {why}. Podés reintentar",
                "the branch is published, but no PR was found: {why}. You can retry"
            )
        }
    }
}

fn filter_label(filter: PrFilter) -> &'static str {
    match filter {
        PrFilter::Open => tr("Abiertos", "Open"),
        PrFilter::Draft => tr("Borradores", "Drafts"),
        PrFilter::Merged => tr("Fusionados", "Merged"),
        PrFilter::Closed => tr("Cerrados", "Closed"),
    }
}

fn state_label(state: PrState) -> (&'static str, u32) {
    match state {
        PrState::Open => (tr("Abierto", "Open"), ink::green()),
        PrState::Draft => (tr("Borrador", "Draft"), ink::muted()),
        PrState::Merged => (tr("Fusionado", "Merged"), ink::blue()),
        PrState::Closed => (tr("Cerrado", "Closed"), ink::red()),
    }
}

pub(super) fn line(text: impl Into<SharedString>, color: u32) -> Div {
    div()
        .px(zpx(12.))
        .py(zpx(3.))
        .text_size(zpx(12.))
        .text_color(rgb(color))
        .child(text.into())
}

pub(super) fn buttons() -> Div {
    row()
        .flex_none()
        .flex_wrap()
        .px(zpx(12.))
        .py(zpx(4.))
        .gap(zpx(8.))
}

/// The provider's page of a request: open it or copy its address.
fn link_buttons(url: &str) -> [Stateful<Div>; 2] {
    let opened = url.to_owned();
    [
        small_button("pr-open", tr("Abrir", "Open").into(), true)
            .on_click(move |_, _, cx| cx.open_url(&opened)),
        copy_button("pr-link", tr("Copiar enlace", "Copy link"), url.into()),
    ]
}

impl ReviewView {
    /// Reads the list of this repository; `more` asks for a longer one.
    pub(super) fn load_pulls(&mut self, more: bool, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let filter = settings::git_view(&root).1;
        let pulls = &mut self.nav.git.pulls;
        if pulls.filter != filter {
            // What is known shows at once, while it is read again.
            if let Some(listed) = pulls.listed.take() {
                pulls.others.push((pulls.filter, listed));
            }
            let known = pulls.others.iter().position(|(f, _)| *f == filter);
            pulls.listed = known.map(|at| pulls.others.swap_remove(at).1);
            pulls.limit = pulls.listed.as_ref().map_or(STEP, |l| l.pulls.len());
            (pulls.filter, pulls.error) = (filter, None);
        }
        pulls.limit = pulls.limit.max(STEP) + if more { STEP } else { 0 };
        pulls.epoch += 1;
        pulls.loading = true;
        let (ws, epoch, limit) = (self.session.workspace(), pulls.epoch, pulls.limit);
        let provider = self.services.pulls.clone();
        let job = cx.background_executor().spawn(async move {
            let repository = provider.repository(&root)?;
            let listing = provider.list(&root, &repository, filter, limit)?;
            Ok::<_, PrError>((repository, listing))
        });
        cx.spawn(async move |this, cx| {
            let read = job.await;
            this.update(cx, |v, cx| {
                if v.session.workspace() != ws || v.nav.git.pulls.epoch != epoch {
                    return;
                }
                let pulls = &mut v.nav.git.pulls;
                pulls.loading = false;
                match read {
                    Ok((repository, listing)) => {
                        pulls.error = None;
                        // The open request follows what is listed now.
                        if let Some(feedback) = &mut pulls.feedback
                            && let Some(pull) =
                                (listing.pulls.iter()).find(|p| p.number == feedback.pull.number)
                        {
                            feedback.pull = pull.clone();
                        }
                        pulls.listed = Some(Listed {
                            repository,
                            pulls: listing.pulls,
                            more: listing.more,
                            at: Instant::now(),
                        });
                        v.read_other_pulls(cx);
                    }
                    Err(error) => pulls.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Once the chosen list arrived, the others are asked for, so choosing one shows it
    /// without waiting. One that fails is read when it is chosen.
    fn read_other_pulls(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let pulls = &mut self.nav.git.pulls;
        if std::mem::replace(&mut pulls.read_ahead, true) {
            return;
        }
        let chosen = pulls.filter;
        let all = [
            PrFilter::Open,
            PrFilter::Draft,
            PrFilter::Merged,
            PrFilter::Closed,
        ];
        for filter in all.into_iter().filter(|f| *f != chosen) {
            let (ws, root) = (self.session.workspace(), root.clone());
            let provider = self.services.pulls.clone();
            let job = cx.background_executor().spawn(async move {
                let repository = provider.repository(&root)?;
                let listing = provider.list(&root, &repository, filter, STEP)?;
                Ok::<_, PrError>((repository, listing))
            });
            cx.spawn(async move |this, cx| {
                let Ok((repository, listing)) = job.await else {
                    return;
                };
                this.update(cx, |v, _| {
                    let pulls = &mut v.nav.git.pulls;
                    // One chosen meanwhile is being read on its own.
                    let held =
                        pulls.filter == filter || pulls.others.iter().any(|(f, _)| *f == filter);
                    if v.session.workspace() == ws && !held {
                        let listed = Listed {
                            repository,
                            pulls: listing.pulls,
                            more: listing.more,
                            at: Instant::now(),
                        };
                        pulls.others.push((filter, listed));
                    }
                })
                .ok();
            })
            .detach();
        }
    }

    pub(super) fn choose_pull_filter(&mut self, filter: PrFilter, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        self.choose_git_view(&root, GitTab::Pulls, filter, cx);
        self.nav.git.pulls.selected = None;
        self.load_pulls(false, cx);
    }

    pub(super) fn open_pull_form(&mut self, cx: &mut Context<Self>) {
        self.show_git_tab(GitTab::Pulls, cx);
        if self.nav.git.pulls.form.is_some() {
            return;
        }
        for field in [Field::Branch, Field::PrBase, Field::PrTitle, Field::PrBody] {
            self.nav.clear(field, cx);
        }
        let pulls = &mut self.nav.git.pulls;
        pulls.done = None;
        pulls.form = Some(Form::default());
        self.prepare_pull(cx);
    }

    pub(super) fn close_pull_form(&mut self, cx: &mut Context<Self>) {
        let pulls = &mut self.nav.git.pulls;
        pulls.form_epoch += 1;
        pulls.form = None;
        cx.notify();
    }

    /// The base field changed: what is previewed is no longer what is asked for.
    pub(super) fn pull_base_changed(&mut self, cx: &mut Context<Self>) {
        let base = self.nav.query(Field::PrBase, cx).trim().to_owned();
        let pulls = &mut self.nav.git.pulls;
        let Some(form) = &mut pulls.form else {
            return;
        };
        if form.asked == base {
            return;
        }
        (form.preview, form.preparing, form.asked) = (None, true, base);
        pulls.form_epoch += 1;
        let (ws, epoch) = (self.session.workspace(), pulls.form_epoch);
        let timer = cx.background_executor().timer(DEBOUNCE);
        cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |v, cx| {
                if v.session.workspace() == ws && v.nav.git.pulls.form_epoch == epoch {
                    v.prepare_pull(cx);
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Reads the repository and the provider for what the form proposes.
    pub(super) fn prepare_pull(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let base = self.nav.query(Field::PrBase, cx).trim().to_owned();
        let pulls = &mut self.nav.git.pulls;
        let Some(form) = &mut pulls.form else {
            return;
        };
        (form.preparing, form.asked) = (true, base.clone());
        pulls.form_epoch += 1;
        let (ws, epoch) = (self.session.workspace(), pulls.form_epoch);
        let (git, write) = (self.services.git.clone(), self.services.git_write.clone());
        let provider = self.services.pulls.clone();
        let job = cx
            .background_executor()
            .spawn(async move { prepare(&*git, &*write, &*provider, &root, Some(&base)) });
        cx.spawn(async move |this, cx| {
            let preview = job.await;
            this.update(cx, |v, cx| {
                if v.session.workspace() == ws && v.nav.git.pulls.form_epoch == epoch {
                    v.pull_prepared(preview, cx);
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn pull_prepared(&mut self, preview: Result<Preview, PrepareError>, cx: &mut Context<Self>) {
        // A title is proposed, never put over one already written.
        if let Ok(preview) = &preview
            // Until there is a branch to propose, its name is not one to suggest.
            && !preview.same_branch()
            && self.nav.query(Field::PrTitle, cx).is_empty()
            && let Some(proposal) = &preview.proposal
        {
            let title = match &proposal.commits[..] {
                [] => String::new(),
                [only] => only.subject.clone(),
                _ => preview.head.clone(),
            };
            let field = self.nav.field(Field::PrTitle).clone();
            field.update(cx, |f, cx| f.type_text(&title, cx));
        }
        if let Some(form) = &mut self.nav.git.pulls.form {
            form.preparing = false;
            form.preview = Some(preview);
        }
        cx.notify();
    }

    /// After the repository was read: a preview of another commit is prepared again.
    pub(super) fn follow_pull_form(&mut self, cx: &mut Context<Self>) {
        let status = &self.nav.git.status;
        let Some(form) = &self.nav.git.pulls.form else {
            return;
        };
        let moved = !form.preparing
            && matches!(&form.preview, Some(Ok(p))
                if p.seen.branch != status.branch
                    || p.seen.revision.head != status.revision.head);
        if moved {
            self.prepare_pull(cx);
        }
    }

    /// Makes the named branch at the current commit, from the form.
    pub(super) fn create_pull_branch(&mut self, cx: &mut Context<Self>) {
        if self.other_tree().is_some() {
            return;
        }
        let Some(root) = self.root.clone() else {
            return;
        };
        let name = self.nav.query(Field::Branch, cx).trim().to_owned();
        let Some(Form {
            preview: Some(Ok(preview)),
            busy,
            failed,
            ..
        }) = &mut self.nav.git.pulls.form
        else {
            return;
        };
        if name.is_empty() || *busy || self.nav.git.writing {
            return;
        }
        // Like a commit: nothing else writes meanwhile.
        if !self.activity.start(Activity::Saving) {
            return;
        }
        (*busy, *failed) = (true, None);
        let seen = preview.seen.clone();
        let service = self.services.git_write.clone();
        let ws = self.session.workspace();
        let job = cx
            .background_executor()
            .spawn(async move { service.create_branch(&root, &seen, &name) });
        cx.spawn(async move |this, cx| {
            let done = job.await;
            this.update(cx, |v, cx| {
                v.activity = Activity::Idle;
                if v.session.workspace() != ws {
                    return;
                }
                if done.is_ok() {
                    v.nav.clear(Field::Branch, cx);
                }
                if let Some(form) = &mut v.nav.git.pulls.form {
                    form.busy = false;
                    form.failed = done.err().map(why);
                    v.prepare_pull(cx);
                }
                v.load_changes(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Fetches the branches named, then does `after`.
    fn update_references(
        &mut self,
        remote: String,
        branches: Vec<String>,
        after: impl FnOnce(&mut Self, Option<String>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let service = self.services.git_write.clone();
        let ws = self.session.workspace();
        let job = cx.background_executor().spawn(async move {
            // One that is gone must not keep the others from arriving.
            let failed: Vec<_> = branches
                .iter()
                .filter_map(|b| service.fetch(&root, &remote, b).err())
                .collect();
            failed.into_iter().next()
        });
        cx.spawn(async move |this, cx| {
            let failed = job.await;
            this.update(cx, |v, cx| {
                if v.session.workspace() == ws {
                    after(v, failed.map(why), cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn update_pull_base(&mut self, cx: &mut Context<Self>) {
        let Some(Form {
            preview: Some(Ok(preview)),
            busy,
            failed,
            ..
        }) = &mut self.nav.git.pulls.form
        else {
            return;
        };
        if std::mem::replace(busy, true) {
            return;
        }
        *failed = None;
        let (remote, base) = (preview.repository.remote.clone(), preview.base.clone());
        let after = |v: &mut Self, error: Option<String>, cx: &mut Context<Self>| {
            if let Some(form) = &mut v.nav.git.pulls.form {
                form.busy = false;
                form.failed = error;
                v.prepare_pull(cx);
            }
        };
        self.update_references(remote, vec![base], after, cx);
    }

    /// Publishes what is missing and creates the request.
    pub(super) fn submit_pull(&mut self, cx: &mut Context<Self>) {
        if self.other_tree().is_some() {
            return;
        }
        let Some(root) = self.root.clone() else {
            return;
        };
        let request = Request {
            title: self.nav.query(Field::PrTitle, cx).trim().to_owned(),
            body: self.nav.query(Field::PrBody, cx).to_owned(),
            draft: false,
        };
        let git = &mut self.nav.git;
        let Some(Form {
            preview: Some(Ok(preview)),
            preparing: false,
            busy: false,
            draft,
            failed,
            ..
        }) = &mut git.pulls.form
        else {
            return;
        };
        if git.pulls.submitting || git.publishing || git.writing {
            return;
        }
        let request = Request {
            draft: *draft,
            ..request
        };
        *failed = None;
        let preview = preview.clone();
        (git.pulls.submitting, git.publishing) = (true, true);
        let write = self.services.git_write.clone();
        let provider = self.services.pulls.clone();
        let ws = self.session.workspace();
        let job = cx
            .background_executor()
            .spawn(async move { submit(&*write, &*provider, &root, &preview, &request) });
        cx.spawn(async move |this, cx| {
            let done = job.await;
            this.update(cx, |v, cx| {
                if v.session.workspace() != ws {
                    return;
                }
                (v.nav.git.pulls.submitting, v.nav.git.publishing) = (false, false);
                match done {
                    Ok(done) => {
                        let (pull, text) = match done {
                            Submitted::Created(pull) => {
                                let n = pull.number;
                                (pull, localize!("PR #{n} creado", "PR #{n} created"))
                            }
                            Submitted::Existing(pull) => {
                                let n = pull.number;
                                let text = localize!(
                                    "Commits publicados en el PR #{n}",
                                    "Commits published to PR #{n}"
                                );
                                (pull, text)
                            }
                        };
                        v.close_pull_form(cx);
                        v.nav.git.pulls.done = Some(pull);
                        v.announce(text, false, cx);
                        v.load_pulls(false, cx);
                    }
                    Err(error) => {
                        let why = submit_why(error);
                        if let Some(form) = &mut v.nav.git.pulls.form {
                            form.failed = Some(why.clone());
                            // What was published is not asked to be published again.
                            v.prepare_pull(cx);
                        }
                        let text = localize!("No se creó el PR: {why}", "PR not created: {why}");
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

    fn reload_feedback(&mut self, cx: &mut Context<Self>) {
        let pulls = &self.nav.git.pulls;
        if let Some(pull) = pulls.feedback.as_ref().map(|f| f.pull.clone()) {
            self.load_feedback(pull, cx);
        }
    }

    /// The files of a request, from the common base to its last commit.
    pub(super) fn show_pull_files(
        &mut self,
        pull: PullRequest,
        goto: Option<Goto>,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let (Some(base), Some(head)) = (pull.base_sha.clone(), pull.head_sha.clone()) else {
            return;
        };
        self.nav.git.history.cancel_opening();
        self.nav.git.pulls.unavailable = None;
        let (ws, ticket) = (self.session.workspace(), self.nav.git.history.opening());
        let service = self.services.git.clone();
        let job = cx
            .background_executor()
            .spawn(async move { service.proposal(&root, &base, &head, 1) });
        cx.spawn(async move |this, cx| {
            let found = job.await;
            this.update(cx, |v, cx| {
                if v.session.workspace() != ws || v.nav.git.history.opening() != ticket {
                    return;
                }
                match found {
                    Ok(Some(proposal)) => {
                        let (n, title) = (pull.number, &pull.title);
                        let label = format!("PR #{n} · {title}");
                        v.open_proposal(proposal.head, proposal.merge_base, label, cx);
                        v.nav.git.history.goto = goto;
                    }
                    Ok(None) => {
                        v.nav.git.pulls.unavailable = Some(
                            tr(
                                "Sus commits no están en este repositorio",
                                "Its commits are not in this repository",
                            )
                            .into(),
                        );
                    }
                    Err(e) => v.nav.git.pulls.unavailable = Some(git_error(&e)),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn open_proposal(
        &mut self,
        mut head: Commit,
        merge_base: String,
        label: String,
        cx: &mut Context<Self>,
    ) {
        head.parents = vec![merge_base];
        self.leave_terminal(cx);
        self.open_compared(head, 0, Some(label), None, cx);
    }

    fn field_box(&self, field: Field, label: &str, height: f32, cx: &mut Context<Self>) -> Div {
        let input = self.nav.field(field);
        let empty = input.read(cx).text().is_empty();
        let focus = input.focus_handle(cx);
        let id = ("pr-field", field as usize);
        div().px(zpx(10.)).py(zpx(3.)).child(
            div()
                .id(id)
                .relative()
                .h(zpx(height))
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
                .when(empty, |el| {
                    el.child(
                        div()
                            .absolute()
                            .left(zpx(10.))
                            .text_color(rgb(ink::muted()))
                            .text_size(zpx(12.))
                            .child(label.to_owned()),
                    )
                })
                .child(input.clone()),
        )
    }

    pub(super) fn pulls_panel(&self, cx: &mut Context<Self>) -> Div {
        let pulls = &self.nav.git.pulls;
        let body = div()
            .id("git-pulls")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_y_scroll();
        let body = match &pulls.form {
            Some(form) => body.children(self.pull_form(form, cx)),
            None => body.children(self.pull_list(cx)),
        };
        div().flex().flex_col().flex_1().min_h_0().child(body)
    }

    fn pull_list(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let pulls = &self.nav.git.pulls;
        let mut out: Vec<AnyElement> = Vec::new();
        let chips = [
            ("pr-filter-open", PrFilter::Open),
            ("pr-filter-draft", PrFilter::Draft),
            ("pr-filter-merged", PrFilter::Merged),
            ("pr-filter-closed", PrFilter::Closed),
        ]
        .map(|(id, filter)| {
            let on = filter == pulls.filter;
            div()
                .id(id)
                .flex_1()
                .flex()
                .justify_center()
                .py(zpx(3.))
                .rounded(zpx(4.))
                .text_size(zpx(11.))
                .text_color(rgb(if on { ink::white() } else { ink::muted() }))
                .when(on, |el| el.bg(rgb(ink::selected())))
                .cursor_pointer()
                .hover(|s| s.text_color(rgb(ink::white())))
                .child(filter_label(filter))
                .on_click(cx.listener(move |v, _, _, cx| v.choose_pull_filter(filter, cx)))
        });
        out.push(
            row()
                .flex_none()
                .mx(zpx(12.))
                .p(zpx(2.))
                .gap(zpx(2.))
                .rounded(zpx(6.))
                .border_1()
                .border_color(rgb(ink::line()))
                .children(chips)
                .into_any_element(),
        );
        let repository = pulls.listed.as_ref().map(|l| l.repository.slug.clone());
        let color = if pulls.loading {
            ink::disabled()
        } else {
            ink::muted()
        };
        let refresh = div()
            .id("pr-refresh")
            .p(zpx(4.))
            .rounded(zpx(4.))
            .child(icon(Icon::Refresh, color))
            .when(!pulls.loading, |el| {
                el.cursor_pointer()
                    .hover(|s| s.bg(rgb(ink::selected())))
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.load_pulls(false, cx);
                        v.reload_feedback(cx);
                    }))
            });
        let new = tool_frame(
            "pr-new",
            Icon::Plus,
            tr("Crear PR", "Create PR"),
            ink::white(),
        )
        .cursor_pointer()
        .bg(rgb(ink::blue()))
        .border_color(rgb(ink::blue()))
        // Dark on the blue of a dark theme, light on that of a light one.
        .text_color(rgb(ink::page()))
        .hover(|s| s.bg(rgb(ink::blue())).opacity(0.85))
        .on_click(cx.listener(|v, _, _, cx| v.open_pull_form(cx)));
        out.push(
            buttons()
                .py(zpx(8.))
                .child(
                    div()
                        .flex_1()
                        .truncate()
                        .text_size(zpx(12.))
                        .text_color(rgb(ink::muted()))
                        .children(repository),
                )
                .child(refresh)
                .child(new)
                .into_any_element(),
        );
        if let Some(pull) = &pulls.done {
            let (n, title) = (pull.number, pull.title.clone());
            let detail = pull.clone();
            let view = small_button("pr-view", tr("Ver detalle", "View detail").into(), true)
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.nav.git.pulls.selected = Some(detail.number);
                    v.load_feedback(detail.clone(), cx);
                }));
            out.push(line(format!("#{n} {title}"), ink::green()).into_any_element());
            let actions = buttons().child(view).children(link_buttons(&pull.url));
            out.push(actions.into_any_element());
        }
        if let Some(error) = &pulls.error {
            let why = pr_why(error);
            let text = match &pulls.listed {
                Some(listed) => {
                    let minutes = listed.at.elapsed().as_secs() / 60;
                    localize!(
                        "No se pudo actualizar: {why}. Datos de hace {minutes} min",
                        "Could not refresh: {why}. Data from {minutes} min ago"
                    )
                }
                None => localize!(
                    "Datos de GitHub no disponibles: {why}",
                    "GitHub data is not available: {why}"
                ),
            };
            out.push(line(text, ink::amber()).into_any_element());
        }
        let Some(listed) = &pulls.listed else {
            return out;
        };
        if listed.pulls.is_empty() && !listed.more {
            let text = tr("No hay PR en esta lista", "No pull requests here");
            out.push(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .items_center()
                    .py(zpx(32.))
                    .gap(zpx(8.))
                    .text_size(zpx(12.))
                    .text_color(rgb(ink::muted()))
                    .child(icon(Icon::Git, ink::muted()))
                    .child(text)
                    .into_any_element(),
            );
        }
        // The one just created may not be in the list shown.
        let done = pulls.done.as_ref();
        let extra = done.filter(|d| {
            pulls.selected == Some(d.number) && listed.pulls.iter().all(|p| p.number != d.number)
        });
        for pull in extra.into_iter().chain(&listed.pulls) {
            out.push(self.pull_row(pull, cx));
        }
        if listed.more {
            let text = tr("Resultados parciales", "Partial results");
            let more = small_button(
                "pr-more",
                tr("Cargar más", "Load more").into(),
                !pulls.loading,
            )
            .on_click(cx.listener(|v, _, _, cx| v.load_pulls(true, cx)));
            out.push(line(text, ink::muted()).into_any_element());
            out.push(buttons().child(more).into_any_element());
        }
        out
    }

    fn pull_row(&self, pull: &PullRequest, cx: &mut Context<Self>) -> AnyElement {
        let pulls = &self.nav.git.pulls;
        let open = pulls.selected == Some(pull.number);
        let (state, color) = state_label(pull.state);
        let number = pull.number;
        let branches = format!("{} → {}", pull.head, pull.base);
        let detail = format!("#{number} · {} · {}", pull.author, pull.updated);
        let small = |text: String| {
            div()
                .truncate()
                .text_size(zpx(11.))
                .text_color(rgb(ink::muted()))
                .child(text)
        };
        let opened = pull.clone();
        let head = div()
            .id(("pr", number as usize))
            .flex()
            .flex_col()
            .flex_none()
            .overflow_hidden()
            .px(zpx(12.))
            .py(zpx(8.))
            .gap(zpx(2.))
            .border_b_1()
            .border_color(rgb(ink::line()))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(ink::selected())))
            .child(
                row()
                    .gap(zpx(8.))
                    .child(div().flex_1().truncate().child(pull.title.clone()))
                    .child(
                        div()
                            .flex_none()
                            .px(zpx(6.))
                            .rounded(zpx(8.))
                            .border_1()
                            .border_color(rgb(color))
                            .text_size(zpx(10.))
                            .text_color(rgb(color))
                            .child(state),
                    ),
            )
            .child(small(detail))
            .child(small(branches).font_family(self.mono))
            .on_click(cx.listener(move |v, _, _, cx| {
                let pulls = &mut v.nav.git.pulls;
                pulls.selected = (pulls.selected != Some(number)).then_some(number);
                pulls.unavailable = None;
                match pulls.selected {
                    Some(_) => v.load_feedback(opened.clone(), cx),
                    None => pulls.feedback = None,
                }
                cx.notify();
            }));
        let mut card = div().flex().flex_col().flex_none().child(head);
        if open {
            card = card.bg(rgb(ink::selected()));
            let revisions = pull.base_sha.is_some() && pull.head_sha.is_some();
            let wanted = pull.clone();
            let files = small_button(
                "pr-files",
                tr("Ver archivos", "View files").into(),
                revisions,
            )
            .on_click(cx.listener(move |v, _, _, cx| v.show_pull_files(wanted.clone(), None, cx)));
            card = card.child(buttons().child(files).children(link_buttons(&pull.url)));
            if let Some(why) = &pulls.unavailable {
                let remote = pulls.listed.as_ref().map(|l| l.repository.remote.clone());
                let branches = vec![pull.base.clone(), pull.head.clone()];
                let wanted = pull.clone();
                let update = small_button(
                    "pr-fetch",
                    tr("Actualizar referencias", "Update references").into(),
                    true,
                )
                .on_click(cx.listener(move |v, _, _, cx| {
                    let Some(remote) = remote.clone() else {
                        return;
                    };
                    let wanted = wanted.clone();
                    let after = move |v: &mut Self, _, cx: &mut Context<Self>| {
                        v.show_pull_files(wanted, None, cx);
                    };
                    v.update_references(remote, branches.clone(), after, cx);
                }));
                card = card
                    .child(line(why.clone(), ink::amber()))
                    .child(buttons().child(update));
            }
            card = card.children(self.feedback_view(number, cx));
        }
        card.into_any_element()
    }

    fn pull_form(&self, form: &Form, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out: Vec<AnyElement> = Vec::new();
        let cancel = tool_button(
            "pr-cancel",
            Icon::Close,
            tr("Cancelar", "Cancel"),
            Reply::Cancel.color(),
            true,
        )
        .on_click(cx.listener(|v, _, _, cx| v.close_pull_form(cx)));
        let title = div().flex_1().child(tr("Nuevo PR", "New PR"));
        out.push(buttons().child(title).child(cancel).into_any_element());
        if let Some(why) = &form.failed {
            out.push(line(why.clone(), ink::red()).into_any_element());
        }
        let base_box = |v: &Self, label: &str, cx: &mut Context<Self>| {
            v.field_box(Field::PrBase, label, 30., cx)
                .into_any_element()
        };
        let preview = match &form.preview {
            Some(Ok(preview)) => preview,
            Some(Err(error)) => {
                out.push(line(prepare_why(error), ink::amber()).into_any_element());
                out.push(base_box(self, tr("Rama de destino", "Target branch"), cx));
                let retry = small_button("pr-retry", tr("Reintentar", "Retry").into(), true)
                    .on_click(cx.listener(|v, _, _, cx| v.prepare_pull(cx)));
                out.push(buttons().child(retry).into_any_element());
                return out;
            }
            None => {
                let text = tr("Preparando…", "Preparing…");
                out.push(line(text, ink::muted()).into_any_element());
                out.push(base_box(self, tr("Rama de destino", "Target branch"), cx));
                return out;
            }
        };
        let (slug, remote) = (&preview.repository.slug, &preview.repository.remote);
        let (head, base) = (&preview.head, &preview.base);
        let repository = localize!(
            "Repositorio: {slug} ({remote})",
            "Repository: {slug} ({remote})"
        );
        out.push(line(repository, ink::muted()).into_any_element());
        let source = localize!("Origen: {head}", "Source: {head}");
        out.push(line(source, ink::white()).into_any_element());
        let target = localize!("Destino: {base}", "Target: {base}");
        out.push(line(target, ink::white()).into_any_element());
        let other = tr("Otra rama de destino…", "Another target branch…");
        out.push(base_box(self, other, cx));
        if preview.same_branch() {
            let text = localize!(
                "Estás en la rama de destino. Creá una rama para proponer los commits; {base} no se reescribe.",
                "You are on the target branch. Create a branch to propose the commits; {base} is not rewritten."
            );
            out.push(line(text, ink::amber()).into_any_element());
            let name = tr("Nombre de la rama nueva", "Name of the new branch");
            out.push(
                self.field_box(Field::Branch, name, 30., cx)
                    .into_any_element(),
            );
            let create = small_button(
                "pr-branch",
                tr("Crear rama", "Create branch").into(),
                !form.busy,
            )
            .on_click(cx.listener(|v, _, _, cx| v.create_pull_branch(cx)));
            out.push(buttons().child(create).into_any_element());
        }
        if preview.stale || preview.proposal.is_none() {
            let text = localize!(
                "Las referencias de {base} están desactualizadas o faltan",
                "What is known of {base} is out of date or missing"
            );
            out.push(line(text, ink::amber()).into_any_element());
            let update = small_button(
                "pr-update",
                tr("Actualizar referencias", "Update references").into(),
                !form.busy,
            )
            .on_click(cx.listener(|v, _, _, cx| v.update_pull_base(cx)));
            out.push(buttons().child(update).into_any_element());
        }
        let mut local: Vec<String> = self
            .nav
            .git
            .status
            .entries
            .iter()
            .map(|e| e.path.display().to_string())
            .collect();
        local.sort();
        local.dedup();
        if !local.is_empty() {
            let (n, paths) = (local.len(), local.join(", "));
            let text = localize!(
                "Quedan fuera {n} archivos con cambios sin commit: {paths}",
                "Left out, {n} files with uncommitted changes: {paths}"
            );
            out.push(line(text, ink::amber()).into_any_element());
        }
        if let Some(open) = &preview.existing {
            let (n, title) = (open.number, &open.title);
            let text = localize!(
                "Ya hay un PR abierto: #{n} {title}",
                "A PR is already open: #{n} {title}"
            );
            out.push(line(text, ink::green()).into_any_element());
            out.push(
                buttons()
                    .children(link_buttons(&open.url))
                    .into_any_element(),
            );
        }
        let proposed = preview.proposal.as_ref().filter(|_| !preview.same_branch());
        if let Some(proposal) = proposed {
            let n = proposal.commits.len();
            let plus = if proposal.more { "+" } else { "" };
            let text = localize!("Commits ({n}{plus})", "Commits ({n}{plus})");
            out.push(line(text, ink::muted()).into_any_element());
            for commit in &proposal.commits {
                let short: String = commit.sha.chars().take(8).collect();
                let text = format!("{short} {}", commit.subject);
                out.push(line(text, ink::white()).truncate().into_any_element());
            }
            let (n, outside) = (preview.files.len(), preview.files_outside);
            let text = match outside {
                0 => localize!("Archivos ({n})", "Files ({n})"),
                _ => localize!(
                    "Archivos ({n}, y {outside} fuera de esta carpeta)",
                    "Files ({n}, and {outside} outside this folder)"
                ),
            };
            out.push(line(text, ink::muted()).into_any_element());
            for entry in &preview.files {
                let text = format!("{} {}", entry.status, entry.path.display());
                out.push(line(text, ink::white()).truncate().into_any_element());
            }
            let (commit, merge_base) = (proposal.head.clone(), proposal.merge_base.clone());
            let label = format!("{base} ← {head}");
            let view = small_button(
                "pr-changes",
                tr("Ver cambios", "View changes").into(),
                !preview.files.is_empty(),
            )
            .on_click(cx.listener(move |v, _, _, cx| {
                v.open_proposal(commit.clone(), merge_base.clone(), label.clone(), cx)
            }));
            out.push(buttons().child(view).into_any_element());
        }
        if preview.same_branch() {
            return out;
        }
        if preview.existing.is_none() {
            let title = tr("Título", "Title");
            out.push(
                self.field_box(Field::PrTitle, title, 30., cx)
                    .into_any_element(),
            );
            let body = tr("Descripción", "Description");
            out.push(
                self.field_box(Field::PrBody, body, 110., cx)
                    .into_any_element(),
            );
            let mark = if form.draft { "✓ " } else { "" };
            let label = format!("{mark}{}", tr("Borrador", "Draft"));
            let draft =
                small_button("pr-draft", label, true).on_click(cx.listener(|v, _, _, cx| {
                    if let Some(form) = &mut v.nav.git.pulls.form {
                        form.draft = !form.draft;
                        cx.notify();
                    }
                }));
            out.push(buttons().child(draft).into_any_element());
        }
        let empty = preview
            .proposal
            .as_ref()
            .is_some_and(|p| p.commits.is_empty());
        if empty {
            let text = tr(
                "No hay commits para proponer",
                "There are no commits to propose",
            );
            out.push(line(text, ink::muted()).into_any_element());
        }
        let label = match (&preview.existing, preview.needs_push) {
            _ if self.nav.git.pulls.submitting => Some(tr("Enviando…", "Sending…")),
            (Some(_), true) => Some(tr("Publicar commits pendientes", "Publish pending commits")),
            (Some(_), false) => None,
            (None, true) => Some(tr(
                "Publicar rama y crear PR",
                "Publish branch and create PR",
            )),
            (None, false) => Some(tr("Crear PR", "Create PR")),
        };
        if let Some(label) = label {
            let ready = preview.proposal.is_some()
                && !empty
                && !form.preparing
                && !form.busy
                && !self.nav.git.publishing
                && !self.nav.git.writing;
            let send = wide_button("pr-submit", label.into(), ready, true)
                .on_click(cx.listener(|v, _, _, cx| v.submit_pull(cx)));
            out.push(
                div()
                    .px(zpx(12.))
                    .py(zpx(6.))
                    .child(send)
                    .into_any_element(),
            );
        }
        out
    }
}
