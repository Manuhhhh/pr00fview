//! Explicit, non-proof runs for the provider panel and their session-local evidence.
use super::*;
use crate::ui::theme::ink;
use gpui::Stateful;
use pr00fview_core::domain::{
    execution::{Outcome, RunReport, RunRequest, Status},
    panel::{Category, Identity, Mode},
};
use std::{
    collections::HashSet,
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
}

#[derive(Default)]
pub(super) struct State {
    active: Option<Active>,
    reports: HashMap<Identity, Recorded>,
    errors: HashMap<Identity, String>,
    opening: Option<u64>,
    fingerprint_epoch: u64,
    checking: bool,
    watching: bool,
}

impl ReviewView {
    pub(super) fn execution_allowed(&self, category: Category, file: &Identity) -> bool {
        matches!(
            (category, file.provider.as_str()),
            (
                Category::Tests,
                "vitest" | "rust-tests" | "blood-tests" | "bun"
            ) | (Category::Properties, "tla-ts")
        ) && self.services.execution.is_some()
            && self.root.as_ref().is_some_and(|root| root.is_absolute())
            && !self.ext.pending
            && self.extension_mode(&file.provider) != Mode::Off
            && !file.path.as_os_str().is_empty()
            && contained(&file.root)
            && contained(&file.path)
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
        self.activity == Activity::Idle && self.execution.opening != Some(self.epoch)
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
        if let Some(active) = &self.execution.active
            && provider.is_none_or(|id| id == active.file.provider)
        {
            active.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// A file asked for has not arrived yet.
    pub(super) fn open_pending(&self) -> bool {
        self.execution.opening == Some(self.epoch)
    }

    pub(super) fn execution_opening(&mut self, cx: &mut Context<Self>) {
        self.cancel_execution(None);
        self.invalidate_execution();
        self.execution.opening = Some(self.epoch);
        cx.notify();
    }

    pub(super) fn execution_opened(&mut self, changed_root: bool) {
        self.execution.opening = None;
        if changed_root {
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
            || self.execution.opening == Some(self.epoch)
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

    #[cfg(test)]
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

    pub(super) fn execution_cancel_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let active = self.execution.active.as_ref()?;
        let waiting = active.cancel.load(Ordering::Relaxed);
        Some(
            self.small_button(
                "execution-cancel".into(),
                if waiting {
                    tr("Cancelando…", "Cancelling…")
                } else {
                    tr("Cancelar ejecución", "Cancel run")
                },
            )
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
        let current = self.execution_current(&file, cx);
        let error = self.execution_error(&file);
        let title = if model {
            let path = path.display();
            localize!(
                "{lang_tool} · {path} · modelo separado",
                "{lang_tool} · {path} · separate model"
            )
        } else {
            format!("{lang_tool} · {}", path.display())
        };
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
                    row()
                        .gap(zpx(8.))
                        .child(div().flex_1().min_w_0().child(title))
                        .child(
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
                    el.child(
                        div()
                            .text_color(rgb(if current { ink::white() } else { ink::amber() }))
                            .child(if current {
                                tr("Resumen de ejecución", "Run summary")
                            } else {
                                tr(
                                    "Resumen de ejecución · desactualizado",
                                    "Run summary · stale",
                                )
                            }),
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

    pub(super) fn execution_row(&self, identity: &Identity, cx: &App) -> Option<Div> {
        self.execution_report(identity)?;
        let outcome = self.execution_outcome(identity);
        let label = outcome.map_or(tr("○ Sin comprobar", "○ Not checked"), outcome_label);
        let current = self.execution_current(identity, cx);
        let text = if current {
            label.to_owned()
        } else {
            format!("{label} · {}", tr("desactualizado", "stale"))
        };
        let color = match outcome.map(|o| &o.status) {
            _ if !current => ink::blue(),
            Some(Status::Passed) => ink::green(),
            Some(Status::Failed | Status::Counterexample) => ink::red(),
            Some(Status::Skipped) => ink::amber(),
            Some(Status::Pending) | None => ink::slate(),
        };
        Some(
            div()
                .pl(zpx(40.))
                .pr(zpx(20.))
                .pb(zpx(6.))
                .text_size(zpx(12.))
                .text_color(rgb(ink::muted()))
                .child(
                    row()
                        .gap(zpx(6.))
                        .child(div().size(zpx(8.)).rounded_full().bg(rgb(color)))
                        .child(div().text_color(rgb(color)).child(text)),
                )
                .when_some(outcome, |el, outcome| {
                    el.when(!outcome.detail.is_empty(), |el| {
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
                    })
                }),
        )
    }
}

fn outcome_label(outcome: &Outcome) -> &'static str {
    match outcome.status {
        Status::Passed => tr("✓ Pasó", "✓ Passed"),
        Status::Failed => tr("× Falló", "× Failed"),
        Status::Skipped => tr("– Omitido", "– Skipped"),
        Status::Pending => tr("○ Pendiente", "○ Pending"),
        Status::Counterexample => tr("× Contraejemplo", "× Counterexample"),
    }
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
}
