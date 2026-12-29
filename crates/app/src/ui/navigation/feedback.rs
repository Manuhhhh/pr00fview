//! What GitHub says about the open pull request: its checks, review threads and reviews. It is
//! read through the provider port off the UI thread. What the user chooses is left in the
//! prompt of an agent, through the delivery of the notes. None of it changes a verdict.
use super::git::Goto;
use super::pulls::{buttons, line, pr_why};
use super::*;
use crate::ui::notes::Sending;
use crate::ui::theme::ink;
use gpui::{AnyElement, ClickEvent, Stateful};
use pr00fview_core::domain::feedback::{
    CheckState, Checks, Decision, Discussion, Item, Review, Thread, message,
};
use pr00fview_core::ports::pull_request::{PrError, PullRequest};
use pr00fview_core::ports::terminal::Undelivered;
use std::time::Instant;

/// How often it is read again while a check is running.
const AGAIN: Duration = Duration::from_secs(30);

/// The last answer that arrived, kept while a newer one cannot be read.
pub(super) struct Answer<T> {
    pub(super) read: Option<(T, Instant)>,
    pub(super) error: Option<PrError>,
}

impl<T> Default for Answer<T> {
    fn default() -> Self {
        Self {
            read: None,
            error: None,
        }
    }
}

impl<T> Answer<T> {
    fn take(&mut self, answer: Result<T, PrError>) {
        match answer {
            Ok(read) => (self.read, self.error) = (Some((read, Instant::now())), None),
            Err(error) => self.error = Some(error),
        }
    }

    pub(super) fn get(&self) -> Option<&T> {
        self.read.as_ref().map(|(read, _)| read)
    }
}

pub(super) struct Feedback {
    pub(super) pull: PullRequest,
    /// `owner/name`, for the message.
    slug: String,
    epoch: u64,
    pub(super) loading: bool,
    pub(super) checks: Answer<Checks>,
    pub(super) discussion: Answer<Discussion>,
    /// The last commit of the local branch of the request, when there is one.
    local: Option<String>,
    pub(super) chosen: Vec<Item>,
}

impl Feedback {
    /// Everything that can be chosen, in the order it is listed.
    pub(super) fn items(&self) -> Vec<Item> {
        let checks = self.checks.get().into_iter().flat_map(|all| {
            all.checks.iter().map(|check| Item::Check {
                commit: all.commit.clone(),
                check: check.clone(),
            })
        });
        let said = self.discussion.get().into_iter().flat_map(|all| {
            let reviews = all.reviews.iter().cloned().map(Item::Review);
            reviews.chain(all.threads.iter().cloned().map(Item::Thread))
        });
        checks.chain(said).collect()
    }

    /// What is chosen and still listed as it was chosen: nothing else is ever sent.
    pub(super) fn picked(&self) -> Vec<Item> {
        let mut items = self.items();
        items.retain(|item| self.chosen.contains(item));
        items
    }

    fn toggle(&mut self, item: Item) {
        match self.chosen.iter().position(|c| *c == item) {
            Some(at) => {
                self.chosen.remove(at);
            }
            None => self.chosen.push(item),
        }
    }

    pub(super) fn request(&self) -> String {
        format!("pull request #{} of {}", self.pull.number, self.slug)
    }
}

fn short(commit: &str) -> String {
    commit.chars().take(8).collect()
}

fn check_label(state: CheckState) -> (&'static str, u32) {
    match state {
        CheckState::Failed => (tr("Falló", "Failed"), ink::red()),
        CheckState::Running => (tr("En curso", "Running"), ink::amber()),
        CheckState::Cancelled => (tr("Cancelado", "Cancelled"), ink::muted()),
        CheckState::Skipped => (tr("Omitido", "Skipped"), ink::muted()),
        CheckState::Passed => (tr("Pasó", "Passed"), ink::green()),
    }
}

fn decision_label(decision: Decision) -> (&'static str, u32) {
    match decision {
        Decision::Approved => (tr("Aprobó", "Approved"), ink::green()),
        Decision::ChangesRequested => (tr("Pide cambios", "Changes requested"), ink::red()),
        Decision::Commented => (tr("Comentó", "Commented"), ink::muted()),
        Decision::Dismissed => (tr("Descartada", "Dismissed"), ink::muted()),
    }
}

fn text(content: impl Into<SharedString>, color: u32) -> Div {
    div()
        .text_size(zpx(11.))
        .text_color(rgb(color))
        .child(content.into())
}

/// One thing that can be chosen: a press on its mark adds it to what is sent.
fn choosable(at: usize, chosen: bool, item: Item, cx: &mut Context<ReviewView>) -> Div {
    let mark = div()
        .id(("pr-choose", at))
        .flex_none()
        .w(zpx(16.))
        .cursor_pointer()
        .text_color(rgb(if chosen { ink::blue() } else { ink::muted() }))
        .child(if chosen { "☑" } else { "☐" })
        .on_click(cx.listener(move |v, _, _, cx| v.choose_feedback(item.clone(), cx)));
    row()
        .flex_none()
        .items_start()
        .px(zpx(12.))
        .py(zpx(3.))
        .gap(zpx(6.))
        .text_size(zpx(12.))
        .child(mark)
}

fn column() -> Div {
    div().flex().flex_col().flex_1().min_w_0()
}

impl ReviewView {
    /// Reads what GitHub says about `pull`; another request starts from nothing.
    pub(super) fn load_feedback(&mut self, pull: PullRequest, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let pulls = &mut self.nav.git.pulls;
        let Some(slug) = pulls.listed.as_ref().map(|l| l.repository.slug.clone()) else {
            return;
        };
        pulls.feedback_epoch += 1;
        let epoch = pulls.feedback_epoch;
        let kept = pulls
            .feedback
            .take()
            .filter(|f| f.pull.number == pull.number);
        let mut feedback = kept.unwrap_or_else(|| Feedback {
            pull: pull.clone(),
            slug,
            epoch,
            loading: true,
            checks: Answer::default(),
            discussion: Answer::default(),
            local: None,
            chosen: Vec::new(),
        });
        (feedback.pull, feedback.epoch, feedback.loading) = (pull.clone(), epoch, true);
        pulls.feedback = Some(feedback);
        let ws = self.session.workspace();
        let provider = self.services.pulls.clone();
        let git = self.services.git.clone();
        let job = cx.background_executor().spawn(async move {
            let local = git.show(&root, &format!("refs/heads/{}", pull.head));
            let local = local.ok().map(|commit| commit.sha);
            match provider.repository(&root) {
                Ok(repository) => (
                    provider.checks(&root, &repository, pull.number),
                    provider.discussion(&root, &repository, pull.number),
                    local,
                ),
                Err(error) => (Err(error.clone()), Err(error), local),
            }
        });
        cx.spawn(async move |this, cx| {
            let (checks, discussion, local) = job.await;
            this.update(cx, |v, cx| {
                if v.session.workspace() != ws {
                    return;
                }
                let Some(feedback) = &mut v.nav.git.pulls.feedback else {
                    return;
                };
                if feedback.epoch != epoch {
                    return;
                }
                feedback.loading = false;
                feedback.local = local;
                feedback.checks.take(checks);
                feedback.discussion.take(discussion);
                feedback.chosen = feedback.picked();
                // The request moved since it was listed: its comparison would be the old one.
                let moved = feedback
                    .discussion
                    .get()
                    .is_some_and(|d| feedback.pull.head_sha.as_deref() != Some(d.commit.as_str()));
                if moved {
                    v.load_pulls(false, cx);
                }
                v.read_feedback_later(epoch, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// While a check is running, it is read again with the window active.
    fn read_feedback_later(&mut self, epoch: u64, cx: &mut Context<Self>) {
        let running = self.nav.git.pulls.feedback.as_ref().is_some_and(|f| {
            f.epoch == epoch
                && f.checks
                    .get()
                    .is_some_and(|c| c.count(CheckState::Running) > 0)
        });
        if !running {
            return;
        }
        let ws = self.session.workspace();
        let timer = cx.background_executor().timer(AGAIN);
        cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |v, cx| {
                let current = v.nav.git.pulls.feedback.as_ref();
                let Some(pull) = current.filter(|f| f.epoch == epoch).map(|f| f.pull.clone())
                else {
                    return;
                };
                if v.session.workspace() != ws {
                    return;
                }
                if v.terminals.window_active {
                    v.load_feedback(pull, cx);
                } else {
                    v.read_feedback_later(epoch, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn choose_feedback(&mut self, item: Item, cx: &mut Context<Self>) {
        if let Some(feedback) = &mut self.nav.git.pulls.feedback {
            feedback.toggle(item);
            cx.notify();
        }
    }

    /// Leaves what is chosen of the open request in the prompt of the agent in `tab`.
    pub(in crate::ui) fn send_feedback(&mut self, tab: u64, cx: &mut Context<Self>) {
        self.close_notes_menu();
        let Some(feedback) = &self.nav.git.pulls.feedback else {
            return;
        };
        let items = feedback.picked();
        if items.is_empty() || self.notes_waiting() {
            return;
        }
        let text = message(&feedback.request(), &items);
        self.deliver(tab, text, Sending::Feedback(items), cx);
    }

    /// What arrived is not chosen any more, so it is not sent twice by mistake.
    pub(in crate::ui) fn feedback_answered(
        &mut self,
        items: Vec<Item>,
        told: Result<(), Undelivered>,
        cx: &mut Context<Self>,
    ) {
        if let Err(why) = told {
            let why = crate::ui::notes::undelivered(why);
            return self.fail(localize!("Sin enviar: {why}.", "Not sent: {why}."), cx);
        }
        if let Some(feedback) = &mut self.nav.git.pulls.feedback {
            feedback.chosen.retain(|item| !items.contains(item));
        }
        let text = tr(
            "Quedó en el prompt del agente, sin enviar",
            "Left in the agent's prompt, not submitted",
        );
        self.announce(text.into(), false, cx);
    }

    /// The comparison of the request at the line of a thread, when it is the version the line
    /// is of; at the top of its file otherwise.
    pub(super) fn show_thread(&mut self, thread: &Thread, cx: &mut Context<Self>) {
        let Some(feedback) = &self.nav.git.pulls.feedback else {
            return;
        };
        let pull = feedback.pull.clone();
        let Some(discussion) = feedback.discussion.get() else {
            return;
        };
        let current = pull.head_sha.as_deref() == Some(discussion.commit.as_str());
        // Named from the top of the repository. Outside the open folder it is in no section.
        let file = thread.file.strip_prefix(&discussion.folder);
        let line = thread.line.filter(|_| current && !thread.outdated);
        let goto = Goto {
            file: PathBuf::from(file.unwrap_or_default()),
            line: line.map(|line| (line, thread.old_side)),
        };
        self.show_pull_files(pull, Some(goto), cx);
    }

    /// The checks, reviews and threads of the open request.
    pub(super) fn feedback_view(&self, number: u64, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let pulls = &self.nav.git.pulls;
        let Some(feedback) = pulls.feedback.as_ref().filter(|f| f.pull.number == number) else {
            return Vec::new();
        };
        let mut out: Vec<AnyElement> = Vec::new();
        let picked = feedback.picked();
        if feedback.loading && feedback.checks.read.is_none() {
            out.push(line(tr("Leyendo…", "Reading…"), ink::muted()).into_any_element());
        }
        let mut at = 0;
        let mut entry = |item: Item, cx: &mut Context<Self>| {
            at += 1;
            choosable(at, picked.contains(&item), item, cx)
        };
        self.answer_notes(&mut out, &feedback.checks, tr("los checks", "the checks"));
        if let Some(all) = feedback.checks.get() {
            let commit = short(&all.commit);
            let title = localize!("Checks · commit {commit}", "Checks · commit {commit}");
            out.push(line(title, ink::muted()).into_any_element());
            self.earlier(&mut out, feedback, &all.commit);
            let failed = all.count(CheckState::Failed);
            let running = all.count(CheckState::Running);
            let summary = match all.checks.len() {
                0 => tr("No hay checks", "There are no checks").to_owned(),
                _ => localize!(
                    "Fallidos: {failed} · en curso: {running}",
                    "Failed: {failed} · running: {running}"
                ),
            };
            let color = if failed > 0 { ink::red() } else { ink::text() };
            out.push(line(summary, color).into_any_element());
            for check in &all.checks {
                let (label, color) = check_label(check.state);
                let item = Item::Check {
                    commit: all.commit.clone(),
                    check: check.clone(),
                };
                let url = check.url.clone();
                let open = url.map(|url| {
                    small_button(("pr-check", out.len()), tr("Abrir", "Open").into(), true)
                        .on_click(move |_, _, cx| cx.open_url(&url))
                });
                out.push(
                    entry(item, cx)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(check.name.clone()),
                        )
                        .child(div().flex_none().text_color(rgb(color)).child(label))
                        .children(open)
                        .into_any_element(),
                );
            }
        }
        self.answer_notes(
            &mut out,
            &feedback.discussion,
            tr("los comentarios", "the comments"),
        );
        if let Some(all) = feedback.discussion.get() {
            let commit = short(&all.commit);
            let title = localize!(
                "Revisiones y comentarios · commit {commit}",
                "Reviews and comments · commit {commit}"
            );
            out.push(line(title, ink::muted()).into_any_element());
            self.earlier(&mut out, feedback, &all.commit);
            for review in &all.reviews {
                out.push(
                    entry(Item::Review(review.clone()), cx)
                        .child(self.review_text(review))
                        .into_any_element(),
                );
            }
            for thread in &all.threads {
                out.push(
                    entry(Item::Thread(thread.clone()), cx)
                        .child(self.thread_text(out.len(), thread, cx))
                        .into_any_element(),
                );
            }
            if all.threads.is_empty() {
                let none = tr("No hay comentarios sin resolver", "No unresolved comments");
                out.push(line(none, ink::muted()).into_any_element());
            }
            if all.more {
                let more = tr(
                    "Hay más en GitHub que los que se muestran",
                    "There are more on GitHub than are shown",
                );
                out.push(line(more, ink::amber()).into_any_element());
            }
        }
        if !feedback.items().is_empty() {
            let n = picked.len();
            let label = localize!("Enviar {n} a un agente", "Send {n} to an agent");
            let ready = n > 0 && !self.notes_waiting();
            let send = small_button("pr-send", label, ready).when(ready, |el| {
                el.on_click(
                    cx.listener(|v, e: &ClickEvent, _, cx| v.open_feedback_menu(e.position(), cx)),
                )
            });
            out.push(buttons().child(send).into_any_element());
        }
        out
    }

    /// Why the last read failed, and how old what is shown is.
    fn answer_notes<T>(&self, out: &mut Vec<AnyElement>, answer: &Answer<T>, what: &str) {
        let Some(error) = &answer.error else {
            return;
        };
        let why = pr_why(error);
        let said = match &answer.read {
            Some((_, at)) => {
                let minutes = at.elapsed().as_secs() / 60;
                localize!(
                    "No se pudieron actualizar {what}: {why}. Datos de hace {minutes} min",
                    "Could not refresh {what}: {why}. Data from {minutes} min ago"
                )
            }
            None => localize!(
                "No se pudieron leer {what}: {why}",
                "Could not read {what}: {why}"
            ),
        };
        out.push(line(said, ink::amber()).into_any_element());
    }

    fn earlier(&self, out: &mut Vec<AnyElement>, feedback: &Feedback, commit: &str) {
        if feedback.local.as_deref().is_some_and(|sha| sha != commit) {
            let said = tr(
                "La rama local tiene otros commits: esto es sobre otra versión",
                "The local branch has other commits: this is about another version",
            );
            out.push(line(said, ink::amber()).into_any_element());
        }
    }

    fn review_text(&self, review: &Review) -> Div {
        let (decision, color) = decision_label(review.decision);
        let head = row()
            .gap(zpx(6.))
            .child(div().truncate().child(review.author.clone()))
            .child(text(decision, color))
            .child(text(short(&review.commit), ink::muted()));
        column().child(head).when(!review.text.is_empty(), |el| {
            el.child(div().child(review.text.clone()))
        })
    }

    fn thread_text(&self, key: usize, thread: &Thread, cx: &mut Context<Self>) -> Div {
        let number = thread.line.or(thread.written);
        let place = match number {
            Some(n) => format!("{}:{n}", thread.file),
            None => thread.file.clone(),
        };
        let wanted = thread.clone();
        let place: Stateful<Div> = div()
            .id(("pr-thread", key))
            .truncate()
            .cursor_pointer()
            .text_color(rgb(ink::blue()))
            .child(place)
            .on_click(cx.listener(move |v, _, _, cx| v.show_thread(&wanted, cx)));
        let commit = short(&thread.commit);
        let written = text(
            localize!("Sobre el commit {commit}", "On commit {commit}"),
            ink::muted(),
        );
        let outdated = thread
            .outdated
            .then(|| text(tr("Desactualizado", "Outdated"), ink::amber()));
        let comments = thread.comments.iter().map(|comment| {
            column()
                .child(text(comment.author.clone(), ink::muted()))
                .child(div().child(comment.text.clone()))
        });
        column()
            .gap(zpx(2.))
            .child(place)
            .child(written)
            .children(outdated)
            .children(comments)
    }
}
