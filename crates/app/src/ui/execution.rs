//! Explicit, non-proof runs for the provider panel and their session-local evidence.
use super::*;
use crate::ui::theme::ink;
use crate::ui::trust::Then;
use gpui::Stateful;
use pr00fview_core::domain::{
    execution::{Outcome, RowOutcome, RunReport, RunRequest, Status},
    panel::{Category, Identity, Mode, Scope},
};
use std::{
    collections::{HashSet, VecDeque},
    path::Component,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

const RECHECK_INTERVAL: Duration = Duration::from_secs(5);

pub(super) fn file_identity(row: &Identity) -> Identity {
    Identity {
        key: String::new(),
        ..row.clone()
    }
}

fn same_file(one: &Identity, other: &Identity) -> bool {
    one.provider == other.provider && one.root == other.root && one.path == other.path
}

fn contained(path: &Path) -> bool {
    path.components()
        .all(|part| matches!(part, Component::Normal(_)))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Trust {
    category: Category,
    file: Identity,
    workspace: PathBuf,
}

impl Trust {
    pub(super) fn prompt(&self) -> String {
        let tool = extensions::provider_name(&self.file.provider);
        let workspace = self.workspace.display();
        let scope = self.file.root.join(&self.file.path);
        let scope = scope.display();
        let kind = if self.file.provider == "tla-ts" {
            tr("modelo", "model")
        } else {
            tr("archivo de tests", "test file")
        };
        localize!(
            "{tool} ejecutará el {kind} {scope} guardado en {workspace}. Continuá solo si confiás en este proyecto: la herramienta puede ejecutar su código con tus permisos.",
            "{tool} will run the saved {kind} {scope} in {workspace}. Continue only if you trust this project: the tool can run its code with your permissions."
        )
    }
}

struct Active {
    category: Category,
    file: Identity,
    cancel: Arc<AtomicBool>,
}

impl Drop for Active {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

struct Recorded {
    request: Arc<RunRequest>,
    report: RunReport,
    expanded: bool,
    observed: Option<(String, Instant)>,
    prefs: (Mode, Vec<PathBuf>),
    /// A file was saved or reloaded here since the run.
    outdated: bool,
}

/// How far a report can be trusted to describe the files as they are now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Freshness {
    /// Its inputs were observed again and are the same.
    Current,
    /// The tool's inputs cannot be observed; nothing was changed here since.
    LastRun,
    Stale,
}

#[derive(Default)]
pub(super) struct State {
    active: Option<Active>,
    /// Files still to run after the active one, when all were asked for.
    queue: VecDeque<Identity>,
    reports: HashMap<Identity, Recorded>,
    errors: HashMap<Identity, String>,
    opening: Option<u64>,
    fingerprint_epoch: u64,
    checking: bool,
    watching: bool,
}

impl ReviewView {
    pub(super) fn execution_allowed(&self, category: Category, file: &Identity) -> bool {
        let external = &self.services.external;
        let runs = match (category, file.provider.as_str()) {
            (Category::Tests, "vitest" | "rust-tests" | "blood-tests" | "bun")
            | (Category::Properties, "tla-ts") => true,
            // An installed one is offered only while it may run in this project.
            (Category::Tests, id) => external.runners.contains(id) && self.ext.allowed.contains(id),
            _ => false,
        };
        runs && self.services.execution.is_some()
            && self.root.as_ref().is_some_and(|root| root.is_absolute())
            && !self.ext.pending
            && self.extension_mode(&file.provider) != Mode::Off
            && !file.path.as_os_str().is_empty()
            && contained(&file.root)
            && contained(&file.path)
    }

    /// Whether what runs now is a file's tests, not another kind of check.
    pub(super) fn tests_running(&self) -> bool {
        let active = self.execution.active.as_ref();
        active.is_some_and(|run| run.category == Category::Tests)
    }

    pub(super) fn extension_mode(&self, id: &str) -> Mode {
        if !self.active(id) {
            return Mode::Off;
        }
        self.ext
            .settings
            .get(id)
            .map_or(Mode::Auto, |prefs| prefs.0)
    }

    fn execution_idle(&self) -> bool {
        self.activity == Activity::Idle && self.execution.opening != Some(self.session.open_epoch())
    }

    fn may_run_file(&self, category: Category, file: &Identity) -> bool {
        self.execution_allowed(category, file)
            && self.execution_idle()
            && self.provider_tab() == Some(category)
            && self
                .rows(category)
                .iter()
                .any(|d| same_file(&d.identity, file))
    }

    pub(super) fn request_execution(
        &mut self,
        category: Category,
        file: &Identity,
        cx: &mut Context<Self>,
    ) {
        if self.discard.is_none()
            && self.may_run_file(category, file)
            && let Some(workspace) = self.root.clone()
        {
            let trust = Trust {
                category,
                file: file_identity(file),
                workspace,
            };
            if self.folder_trusted {
                self.confirm_execution(trust, cx);
            } else {
                self.ask(Pending::Run(trust), cx);
            }
        }
    }

    /// The files whose listed tests can be run from the panel, in its order.
    pub(super) fn runnable_tests(&self) -> Vec<Identity> {
        let mut seen = HashSet::new();
        self.gathered
            .declarations(Category::Tests)
            .iter()
            .map(|d| file_identity(&d.identity))
            .filter(|file| self.execution_allowed(Category::Tests, file))
            .filter(|file| seen.insert(file.clone()))
            .collect()
    }

    /// Runs every listed test of the project, one file after another, so each row gets its
    /// own result.
    pub(super) fn run_all_tests(&mut self, cx: &mut Context<Self>) {
        if !self.execution_idle() || !self.trusted_for(Then::Tests, cx) {
            return;
        }
        self.leave_terminal(cx);
        if self.view == View::Rust {
            self.view = View::Both;
        }
        self.choose_tab(Category::Tests, cx);
        // Only a visible row can be run: a search would leave tests out without saying so.
        self.panel.set_query(Category::Tests, "");
        self.sync_search(cx);
        self.choose_scope(Scope::Project, cx);
        self.execution.queue = self.runnable_tests().into();
        self.run_queued(cx);
    }

    /// Starts the next queued file that can still be run.
    fn run_queued(&mut self, cx: &mut Context<Self>) {
        while self.execution.active.is_none()
            && let Some(workspace) = self.root.clone()
            && let Some(file) = self.execution.queue.pop_front()
        {
            let trust = Trust {
                category: Category::Tests,
                file,
                workspace,
            };
            self.confirm_execution(trust, cx);
        }
    }

    pub(super) fn confirm_execution(&mut self, trust: Trust, cx: &mut Context<Self>) {
        let Trust {
            category,
            workspace,
            file,
        } = trust;
        if self.root.as_ref() != Some(&workspace) || !self.may_run_file(category, &file) {
            return;
        }
        let Some(dispatch) = self.services.execution.clone() else {
            return;
        };
        if !self.activity.start(Activity::Executing) {
            return;
        }
        self.invalidate_execution();
        let prefs = self
            .ext
            .settings
            .get(&file.provider)
            .cloned()
            .unwrap_or_default();
        let request = Arc::new(RunRequest {
            workspace,
            file: file.clone(),
            rows: self
                .gathered
                .declarations(category)
                .iter()
                .filter(|d| same_file(&d.identity, &file))
                .cloned()
                .collect(),
        });
        let cancel = Arc::new(AtomicBool::new(false));
        self.execution.active = Some(Active {
            category,
            file: file.clone(),
            cancel: cancel.clone(),
        });
        self.execution.errors.remove(&file);
        let token = cancel.clone();
        let task = cx.background_executor().spawn(async move {
            let result = if token.load(Ordering::Relaxed) {
                Err(String::new()) // Already cancelled; never published.
            } else {
                dispatch.run(&request, &token)
            };
            let observed = if result
                .as_ref()
                .is_ok_and(|report| report.fingerprint.is_some())
                && !token.load(Ordering::Relaxed)
            {
                dispatch
                    .fingerprint(&request)
                    .ok()
                    .map(|key| (key, Instant::now()))
            } else {
                None
            };
            (request, result, observed)
        });
        cx.spawn(async move |this, cx| {
            let (request, result, observed) = task.await;
            this.update(cx, |view, cx| {
                let keep = !cancel.load(Ordering::Relaxed)
                    && view.root.as_ref() == Some(&request.workspace)
                    && view.extension_mode(&file.provider) != Mode::Off;
                // A cancelled run still owns the activity until its worker has returned.
                view.execution.active = None;
                view.activity = Activity::Idle;
                if keep {
                    match result {
                        Ok(report) => {
                            view.execution.fingerprint_epoch += 1;
                            view.execution.reports.insert(
                                file,
                                Recorded {
                                    request,
                                    report,
                                    expanded: false,
                                    observed,
                                    prefs,
                                    outdated: false,
                                },
                            );
                            view.watch_execution(cx);
                        }
                        Err(error) => {
                            view.execution.errors.insert(file, error);
                            view.invalidate_execution();
                            view.refresh_execution(cx);
                        }
                    }
                } else {
                    view.refresh_execution(cx);
                }
                view.run_queued(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn cancel_execution(&mut self, provider: Option<&str>) {
        if matches!(self.discard, Some(Pending::Run(_))) {
            self.discard = None;
        }
        self.execution
            .queue
            .retain(|file| provider.is_some_and(|id| id != file.provider));
        if let Some(active) = &self.execution.active
            && provider.is_none_or(|id| id == active.file.provider)
        {
            active.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// A file asked for has not arrived yet.
    pub(super) fn open_pending(&self) -> bool {
        self.execution.opening == Some(self.session.open_epoch())
    }

    pub(super) fn execution_opening(&mut self, cx: &mut Context<Self>) {
        self.cancel_execution(None);
        self.invalidate_execution();
        self.execution.opening = Some(self.session.open_epoch());
        cx.notify();
    }

    pub(super) fn execution_opened(&mut self, changed_root: bool) {
        self.execution.opening = None;
        if changed_root {
            self.execution.queue.clear();
            self.execution.reports.clear();
            self.execution.errors.clear();
        }
    }

    pub(super) fn invalidate_execution(&mut self) {
        self.execution.fingerprint_epoch += 1;
        for recorded in self.execution.reports.values_mut() {
            recorded.observed = None;
        }
    }

    /// Files changed: a report whose inputs cannot be observed no longer describes them.
    pub(super) fn outdate_execution(&mut self) {
        for recorded in self.execution.reports.values_mut() {
            recorded.outdated = true;
        }
    }

    fn watch_execution(&mut self, cx: &mut Context<Self>) {
        if self.execution.watching {
            return;
        }
        self.execution.watching = true;
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            loop {
                bg.timer(RECHECK_INTERVAL).await;
                match this.update(cx, |view, cx| {
                    if view.execution.reports.is_empty() {
                        view.execution.watching = false;
                        false
                    } else {
                        view.refresh_execution(cx);
                        true
                    }
                }) {
                    Ok(true) => (),
                    _ => break,
                }
            }
        })
        .detach();
    }

    pub(super) fn refresh_execution(&mut self, cx: &mut Context<Self>) {
        if self.execution.reports.is_empty()
            || self.execution.checking
            || self.activity != Activity::Idle
            || self.execution.opening == Some(self.session.open_epoch())
            || self.ext.pending
        {
            return;
        }
        let Some(dispatch) = self.services.execution.clone() else {
            return;
        };
        let Some(category) = self.provider_tab().filter(|_| self.view != View::Rust) else {
            return;
        };
        let visible: HashSet<_> = self
            .rows(category)
            .iter()
            .map(|row| file_identity(&row.identity))
            .collect();
        let requests: Vec<_> = visible
            .iter()
            .filter_map(|file| {
                let recorded = self.execution.reports.get(file)?;
                (self.extension_mode(&file.provider) != Mode::Off
                    && recorded.report.fingerprint.is_some())
                .then(|| recorded.request.clone())
            })
            .collect();
        if requests.is_empty() {
            return;
        }
        self.execution.checking = true;
        let epoch = self.execution.fingerprint_epoch;
        let task = cx.background_executor().spawn(async move {
            requests
                .into_iter()
                .map(|req| {
                    let observed = dispatch
                        .fingerprint(&req)
                        .ok()
                        .map(|key| (key, Instant::now()));
                    (req.file.clone(), observed)
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let observations = task.await;
            this.update(cx, |view, cx| {
                view.execution.checking = false;
                if view.execution.fingerprint_epoch != epoch {
                    view.refresh_execution(cx);
                    return;
                }
                for (file, observed) in observations {
                    if let Some(recorded) = view.execution.reports.get_mut(&file) {
                        recorded.observed = observed;
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn execution_checking(&self) -> bool {
        self.execution.checking
    }

    pub(super) fn execution_report(&self, file: &Identity) -> Option<&RunReport> {
        self.execution
            .reports
            .get(&file_identity(file))
            .map(|recorded| &recorded.report)
    }

    pub(super) fn execution_error(&self, file: &Identity) -> Option<&str> {
        self.execution
            .errors
            .get(&file_identity(file))
            .map(String::as_str)
    }

    pub(super) fn execution_current(&self, file: &Identity, cx: &App) -> bool {
        self.execution
            .reports
            .get(&file_identity(file))
            .is_some_and(|recorded| {
                let prefs = self
                    .ext
                    .settings
                    .get(&file.provider)
                    .cloned()
                    .unwrap_or_default();
                recorded.prefs == prefs
                    && self.extension_mode(&file.provider) != Mode::Off
                    && recorded.report.is_current(
                        recorded
                            .observed
                            .as_ref()
                            .filter(|(_, checked)| checked.elapsed() < RECHECK_INTERVAL * 2)
                            .map(|(key, _)| key.as_str()),
                        self.draft_modified(cx),
                    )
            })
    }

    pub(super) fn execution_freshness(&self, file: &Identity, cx: &App) -> Freshness {
        if self.execution_current(file, cx) {
            return Freshness::Current;
        }
        let unobservable = self
            .execution
            .reports
            .get(&file_identity(file))
            .is_some_and(|recorded| {
                let prefs = self.ext.settings.get(&file.provider);
                recorded.report.fingerprint.is_none()
                    && !recorded.outdated
                    && recorded.prefs == prefs.cloned().unwrap_or_default()
                    && self.extension_mode(&file.provider) != Mode::Off
            });
        if unobservable && !self.draft_modified(cx) {
            Freshness::LastRun
        } else {
            Freshness::Stale
        }
    }

    pub(super) fn execution_cancel_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let active = self.execution.active.as_ref()?;
        let waiting = active.cancel.load(Ordering::Relaxed);
        let left = self.execution.queue.len();
        let label = if waiting {
            tr("Cancelando…", "Cancelling…").to_owned()
        } else if left > 0 {
            localize!(
                "Cancelar ejecución · faltan {left}",
                "Cancel run · {left} left"
            )
        } else {
            tr("Cancelar ejecución", "Cancel run").to_owned()
        };
        Some(
            self.small_button("execution-cancel".into(), label)
                .when(!waiting, |el| {
                    el.on_click(cx.listener(|v, _, _, cx| {
                        v.cancel_execution(None);
                        cx.notify();
                    }))
                }),
        )
    }

    pub(super) fn execution_file(
        &self,
        category: Category,
        file: Identity,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !self.execution_allowed(category, &file) {
            return None;
        }
        let lang_tool = extensions::provider_name(&file.provider);
        let path = file.root.join(&file.path);
        let model = file.provider == "tla-ts";
        let recorded = self.execution.reports.get(&file);
        let diagnostics_file = file.clone();
        let freshness = self.execution_freshness(&file, cx);
        let error = self.execution_error(&file);
        let folder = path
            .parent()
            .filter(|folder| !folder.as_os_str().is_empty())
            .map(|folder| format!("{}/", folder.display()));
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let title = row()
            .flex_1()
            .min_w_0()
            .gap(zpx(6.))
            .child(file_icon(&path))
            .child(
                div()
                    .flex_none()
                    .text_color(rgb(theme::syntax_on("type", ink::card())))
                    .child(lang_tool),
            )
            .child(
                row()
                    .min_w_0()
                    // The folder gives way first: the name says which file it is.
                    .children(folder.map(|folder| {
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(ink::muted()))
                            .child(folder)
                    }))
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(ink::white()))
                            .child(name.into_owned()),
                    ),
            )
            .when(model, |el| {
                el.child(
                    div()
                        .flex_none()
                        .text_color(rgb(ink::muted()))
                        .child(tr("modelo separado", "separate model")),
                )
            });
        let enabled = self.execution_idle();
        let action = if model {
            tr("Comprobar modelo", "Check model")
        } else {
            tr("Ejecutar archivo", "Run file")
        };
        Some(
            div()
                .px(zpx(20.))
                .py(zpx(8.))
                .text_size(zpx(12.))
                .border_t_1()
                .border_color(rgb(ink::line()))
                .child(
                    row().gap(zpx(8.)).child(title).child(
                        self.small_button(format!("run-file-{index}").into(), action)
                            .when(!enabled, |el| el.text_color(rgb(ink::muted())))
                            .when(enabled, |el| {
                                el.on_click(cx.listener(move |v, _, _, cx| {
                                    v.request_execution(category, &file, cx)
                                }))
                            }),
                    ),
                )
                .when_some(recorded, |el, recorded| {
                    let report = &recorded.report;
                    let expanded = recorded.expanded;
                    let counts = tally(&report.rows, recorded.request.rows.len());
                    el.child(
                        row()
                            .flex_wrap()
                            .gap(zpx(8.))
                            .child(
                                div()
                                    .text_color(rgb(if freshness == Freshness::Stale {
                                        ink::amber()
                                    } else {
                                        ink::white()
                                    }))
                                    .child(match freshness {
                                        Freshness::Current => {
                                            tr("Resumen de ejecución", "Run summary")
                                        }
                                        Freshness::LastRun => tr("Última ejecución", "Last run"),
                                        Freshness::Stale => tr(
                                            "Resumen de ejecución · desactualizado",
                                            "Run summary · stale",
                                        ),
                                    }),
                            )
                            .children(counts.into_iter().map(|(status, count)| {
                                let (label, color) = outcome_badge(status, freshness);
                                div()
                                    .text_color(rgb(color))
                                    .child(format!("{label} {count}"))
                            })),
                    )
                    .child(div().child(report.summary.clone()))
                    .children(visible_diagnostics(&report.diagnostics, expanded).map(
                        |diagnostic| {
                            div()
                                .text_color(rgb(ink::muted()))
                                .child(diagnostic.clone())
                        },
                    ))
                    .when(
                        report.diagnostics.iter().any(|s| long_diagnostic(s)),
                        |el| {
                            let label = if expanded {
                                tr("Ocultar detalles", "Hide details")
                            } else {
                                tr("Ver diagnósticos", "Show diagnostics")
                            };
                            el.child(
                                row().child(
                                    self.small_button(format!("run-details-{index}").into(), label)
                                        .on_click(cx.listener(move |view, _, _, cx| {
                                            if let Some(saved) =
                                                view.execution.reports.get_mut(&diagnostics_file)
                                            {
                                                saved.expanded = !saved.expanded;
                                                cx.notify();
                                            }
                                        })),
                                ),
                            )
                        },
                    )
                })
                .when_some(error, |el, error| {
                    el.child(div().text_color(rgb(ink::amber())).child(error.to_owned()))
                }),
        )
    }

    pub(super) fn execution_outcome(&self, identity: &Identity) -> Option<&Outcome> {
        let report = self.execution_report(identity)?;
        let mut rows = report.rows.iter().filter(|row| row.identity == *identity);
        rows.next()
            .filter(|_| rows.next().is_none())
            .map(|row| &row.outcome)
    }

    /// The result of one row's last run, on the row itself. `None` before the first run.
    pub(super) fn execution_badge(&self, identity: &Identity, cx: &App) -> Option<Div> {
        self.execution_report(identity)?;
        let freshness = self.execution_freshness(identity, cx);
        let status = self.execution_outcome(identity).map(|o| o.status);
        let (label, color) = outcome_badge(status, freshness);
        let text = if freshness == Freshness::Stale {
            format!("{label} · {}", tr("desactualizado", "stale"))
        } else {
            label.to_owned()
        };
        Some(
            div()
                .flex_none()
                .text_size(zpx(12.))
                .text_color(rgb(color))
                .child(text),
        )
    }

    /// What the tool said about one row, below it: a failure's message or a counterexample.
    pub(super) fn execution_detail(&self, identity: &Identity) -> Option<Div> {
        let outcome = self
            .execution_outcome(identity)
            .filter(|o| !o.detail.is_empty() || !o.trace.is_empty())?;
        Some(
            div()
                .pl(zpx(40.))
                .pr(zpx(20.))
                .pb(zpx(6.))
                .text_size(zpx(12.))
                .text_color(rgb(ink::muted()))
                .when(!outcome.detail.is_empty(), |el| {
                    el.child(div().child(outcome.detail.clone()))
                })
                .when(!outcome.trace.is_empty(), |el| {
                    el.child(div().child(tr("Pasos", "Steps"))).children(
                        outcome
                            .trace
                            .iter()
                            .enumerate()
                            .map(|(i, step)| div().child(format!("{}. {step}", i + 1))),
                    )
                }),
        )
    }
}

/// The label and color of a result; `None` is a row the run said nothing about. The glyph
/// alone tells passed from failed, and a stale result never keeps its color.
fn outcome_badge(status: Option<Status>, freshness: Freshness) -> (&'static str, u32) {
    let (label, color) = match status {
        Some(Status::Passed) => (tr("✓ Pasó", "✓ Passed"), ink::green()),
        Some(Status::Failed) => (tr("× Falló", "× Failed"), ink::red()),
        Some(Status::Counterexample) => (tr("× Contraejemplo", "× Counterexample"), ink::red()),
        Some(Status::Skipped) => (tr("– Omitido", "– Skipped"), ink::amber()),
        Some(Status::Pending) => (tr("○ Pendiente", "○ Pending"), ink::slate()),
        None => (tr("○ Sin comprobar", "○ Not checked"), ink::slate()),
    };
    if freshness == Freshness::Stale {
        (label, ink::blue())
    } else {
        (label, color)
    }
}

/// How many of a file's `total` rows had each result, failures first and without zeros.
fn tally(rows: &[RowOutcome], total: usize) -> Vec<(Option<Status>, usize)> {
    [
        Status::Failed,
        Status::Counterexample,
        Status::Passed,
        Status::Skipped,
        Status::Pending,
    ]
    .into_iter()
    .map(|status| {
        let count = rows.iter().filter(|r| r.outcome.status == status).count();
        (Some(status), count)
    })
    .chain([(None, total.saturating_sub(rows.len()))])
    .filter(|(_, count)| *count > 0)
    .collect()
}

// Keep the counterexample visible even if TLC repeats its trace in stdout.
fn long_diagnostic(text: &str) -> bool {
    text.len() > 240 || text.lines().count() > 2
}

fn visible_diagnostics(diagnostics: &[String], expanded: bool) -> impl Iterator<Item = &String> {
    diagnostics
        .iter()
        .filter(move |s| expanded || !long_diagnostic(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_output_can_be_expanded_without_hiding_freshness_warnings() {
        let messages = vec![
            "stdout: TLC\nState 1\nState 2\nState 3".to_string(),
            "TLA-ts runtime or dependency closure is not pinned".to_string(),
            "x".repeat(1024),
        ];
        assert!(visible_diagnostics(&messages, false).eq(&messages[1..2]));
        assert!(visible_diagnostics(&messages, true).eq(&messages));
    }

    #[test]
    fn a_result_says_passed_or_failed_and_a_stale_one_loses_its_color() {
        let shown = |status, freshness| outcome_badge(status, freshness);
        for freshness in [Freshness::Current, Freshness::LastRun] {
            let (passed, green) = shown(Some(Status::Passed), freshness);
            let (failed, red) = shown(Some(Status::Failed), freshness);
            assert_eq!((passed, green), (tr("✓ Pasó", "✓ Passed"), ink::green()));
            assert_eq!((failed, red), (tr("× Falló", "× Failed"), ink::red()));
        }
        let stale = shown(Some(Status::Passed), Freshness::Stale);
        assert_eq!(stale.1, ink::blue());
        assert_ne!(shown(None, Freshness::Current).1, ink::green());
    }

    #[test]
    fn the_tally_counts_failures_first_and_rows_without_a_result() {
        let row = |status| RowOutcome {
            identity: Identity {
                provider: "rust-tests".into(),
                root: "".into(),
                path: "src/lib.rs".into(),
                key: "a".into(),
            },
            outcome: Outcome {
                status,
                detail: String::new(),
                trace: vec![],
            },
        };
        let rows = [Status::Passed, Status::Failed, Status::Passed].map(row);
        assert_eq!(
            tally(&rows, 4),
            [
                (Some(Status::Failed), 1),
                (Some(Status::Passed), 2),
                (None, 1)
            ]
        );
        assert!(tally(&[], 0).is_empty());
    }
}
