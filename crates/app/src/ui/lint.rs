//! Linting the open file on request: what the installed linters say about it, listed under
//! the editor and marked in its margin. A finding is never verification evidence.
use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use gpui::{Div, FontWeight, Stateful, div, prelude::*, rgb};
use pr00fview_core::{
    domain::diagnostic::{Diagnostic, Severity},
    ports::files::FileReader,
};

use super::editor::Mark;
use super::settings::zpx;
use super::style::*;
use super::theme::ink;
use super::{Context, Draft, ReviewView, localize, tr};

/// An installed linter: what it is called and which files it checks.
#[derive(Debug, Clone)]
pub struct LinterInfo {
    pub id: String,
    pub name: String,
    pub suffixes: Vec<String>,
}

impl LinterInfo {
    fn handles(&self, file: &Path) -> bool {
        let name = file.as_os_str().as_encoded_bytes();
        self.suffixes
            .iter()
            .any(|suffix| name.ends_with(suffix.as_bytes()))
    }
}

/// The last run, and the one in progress.
#[derive(Default)]
pub(super) struct Lint {
    ticket: u64,
    cancel: Arc<AtomicBool>,
    pub(super) report: Option<Report>,
}

pub(super) struct Report {
    workspace: u64,
    path: PathBuf,
    /// The text that was checked: the findings' lines mean nothing in another one.
    text: String,
    pub(super) running: bool,
    pub(super) findings: Vec<Diagnostic>,
    pub(super) errors: Vec<String>,
}

/// The text on screen, which is the saved one when a run starts.
struct Saved(PathBuf, Vec<u8>);

impl FileReader for Saved {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        match path == self.0 {
            true => Ok(self.1.clone()),
            false => Err(io::ErrorKind::NotFound.into()),
        }
    }
}

pub(super) fn severity_mark(severity: Severity) -> (&'static str, u32) {
    match severity {
        Severity::Error => ("✕", ink::red()),
        Severity::Warning => ("!", ink::amber()),
        Severity::Info => ("i", ink::blue()),
    }
}

impl ReviewView {
    fn relative(&self, path: &Path) -> Option<PathBuf> {
        path.strip_prefix(self.root.as_ref()?)
            .ok()
            .map(Path::to_owned)
    }

    /// Whether some installed linter checks the file at `path`.
    pub(super) fn lintable(&self, path: &Path) -> bool {
        self.relative(path).is_some_and(|file| {
            let linters = &self.services.external.linters;
            linters
                .iter()
                .any(|l| l.handles(&file) && self.active(&l.id))
        })
    }

    /// Stops the running tools; their answers are dropped.
    pub(super) fn cancel_lint(&mut self) {
        self.lint.cancel.store(true, Ordering::Relaxed);
        self.lint.ticket += 1;
        if self.lint.report.as_ref().is_some_and(|r| r.running) {
            self.lint.report = None;
        }
    }

    fn close_lint(&mut self, cx: &mut Context<Self>) {
        self.cancel_lint();
        self.lint.report = None;
        cx.notify();
    }

    /// Runs every linter that checks the open file, only on request and only when the file
    /// is saved.
    pub(super) fn lint_open(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = &self.editor else {
            return;
        };
        let (path, editor) = (draft.path.clone(), draft.editor.read(cx));
        if editor.modified() {
            self.notice = Some(
                tr(
                    "Guardá el archivo antes de pasar el linter",
                    "Save the file before linting",
                )
                .into(),
            );
            cx.notify();
            return;
        }
        let text = editor.text().to_string();
        let (Some(root), Some(file)) = (self.root.clone(), self.relative(&path)) else {
            return;
        };
        self.cancel_lint();
        self.lint.cancel = Arc::default();
        let (ticket, workspace) = (self.lint.ticket, self.workspace);
        self.lint.report = Some(Report {
            workspace,
            path,
            text: text.clone(),
            running: true,
            findings: Vec::new(),
            errors: Vec::new(),
        });
        let (bind, cancel) = (
            self.services.external.lint.clone(),
            self.lint.cancel.clone(),
        );
        let off: Vec<String> = self
            .services
            .external
            .linters
            .iter()
            .filter(|l| !self.active(&l.id))
            .map(|l| l.name.clone())
            .collect();
        let job = cx.background_executor().spawn(async move {
            let reader = Saved(file.clone(), text.into_bytes());
            let (mut findings, mut errors) = (Vec::new(), Vec::new());
            let linters = bind(&root);
            let on = linters
                .iter()
                .filter(|l| l.handles(&file) && !off.iter().any(|name| name == l.name()));
            for linter in on {
                // Cancelled, or the permission is changing: nothing else starts.
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                match linter.lint(&file, &reader, &cancel) {
                    Ok(found) => findings.extend(found),
                    Err(error) => errors.push(error),
                }
            }
            findings.sort_by_key(|d| (d.line, d.severity));
            (findings, errors)
        });
        cx.spawn(async move |this, cx| {
            let (findings, errors) = job.await;
            this.update(cx, |v, cx| {
                if v.lint.ticket != ticket || v.workspace != workspace {
                    return;
                }
                if let Some(report) = &mut v.lint.report {
                    report.running = false;
                    report.findings = findings;
                    report.errors = errors;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// The run about the file in the editor, in this workspace.
    fn lint_report(&self, path: &Path) -> Option<&Report> {
        let report = self.lint.report.as_ref()?;
        (report.path == path && report.workspace == self.workspace).then_some(report)
    }

    /// Adds the findings to the margin, one mark per line, the most serious one. A line that
    /// already has a mark keeps it.
    pub(super) fn lint_marks(&self, draft: &Draft, cx: &gpui::App, marks: &mut Vec<Option<Mark>>) {
        let editor = draft.editor.read(cx);
        let Some(report) = self
            .lint_report(&draft.path)
            .filter(|r| !r.findings.is_empty() && r.text == editor.text())
        else {
            return;
        };
        let lines = editor.line_count();
        if marks.len() < lines {
            marks.resize(lines, None);
        }
        for found in &report.findings {
            if let Some(mark @ None) = marks.get_mut(found.line - 1) {
                let (glyph, color) = severity_mark(found.severity);
                *mark = Some(Mark {
                    glyph,
                    color,
                    active: false,
                    function: None,
                });
            }
        }
    }

    /// The list under the editor; nothing until a run is asked for.
    pub(super) fn lint_panel(
        &self,
        draft: &Draft,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let report = self.lint_report(&draft.path)?;
        let outdated = report.text != draft.editor.read(cx).text();
        let count = report.findings.len();
        let title = if report.running {
            tr("Linter · en ejecución…", "Linter · running…").to_owned()
        } else {
            localize!("Linter · {count} hallazgos", "Linter · {count} findings")
        };
        let file = self
            .relative(&report.path)
            .unwrap_or_else(|| report.path.clone())
            .display()
            .to_string();
        let note = |text: String, color: u32| div().px(zpx(16.)).text_color(rgb(color)).child(text);
        let editor = draft.editor.clone();
        Some(
            div()
                .id("lint-panel")
                .flex_none()
                .max_h(zpx(180.))
                .overflow_y_scroll()
                .border_t_1()
                .border_color(rgb(ink::line()))
                .text_size(zpx(12.))
                .line_height(zpx(22.))
                .child(
                    row()
                        .px(zpx(16.))
                        .gap(zpx(8.))
                        .child(
                            div()
                                .flex_1()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title),
                        )
                        .child(
                            small_button("lint-close", tr("Cerrar", "Close").into(), true)
                                .on_click(cx.listener(|v, _, _, cx| v.close_lint(cx))),
                        ),
                )
                .when(outdated, |el| {
                    el.child(note(
                        tr(
                            "El archivo cambió desde esta pasada",
                            "The file changed since this run",
                        )
                        .into(),
                        ink::muted(),
                    ))
                })
                .children(report.errors.iter().map(|e| note(e.clone(), ink::amber())))
                .children(report.findings.iter().enumerate().map(|(at, found)| {
                    let (glyph, color) = severity_mark(found.severity);
                    let (line, editor) = (found.line, editor.clone());
                    row()
                        .id(("lint-finding", at))
                        .px(zpx(16.))
                        .gap(zpx(8.))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(ink::selected())))
                        .child(div().w(zpx(10.)).text_color(rgb(color)).child(glyph))
                        .child(
                            div()
                                .text_color(rgb(ink::muted()))
                                .child(format!("{file}:{line}")),
                        )
                        .child(div().flex_1().min_w_0().child(found.message.clone()))
                        .child(
                            div()
                                .text_color(rgb(ink::muted()))
                                .child(found.source.clone()),
                        )
                        .on_click(move |_, _, cx| {
                            editor.update(cx, |e, cx| e.go_to(line - 1, cx));
                        })
                })),
        )
    }
}
