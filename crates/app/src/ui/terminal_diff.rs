//! The changes of the visible terminal's folder, beside it. Read only.
use super::*;
use gpui::{ListOffset, list};
use proofview_core::domain::diff::{Kind, parse};
use proofview_core::ports::navigation::Navigation;

/// Enough to review a work in progress; a larger diff says it was cut.
const MAX_LINES: usize = 4000;

pub(super) struct FileDiff {
    pub(super) path: String,
    pub(super) added: usize,
    pub(super) removed: usize,
    lines: Vec<CodeLine>,
    error: Option<String>,
}

struct CodeLine {
    kind: Kind,
    number: usize,
    text: SharedString,
    styles: Highlights,
}

#[derive(Clone, Copy)]
enum DiffRow {
    Totals,
    Summary(usize),
    Title(usize),
    Code(usize, usize),
    Error(usize),
    Cut,
}

pub(super) struct DiffPanel {
    pub(super) open: bool,
    /// Folder the content belongs to.
    folder: Option<PathBuf>,
    epoch: u64,
    /// `None` while the first load of this folder runs.
    pub(super) status: Option<Result<(), String>>,
    pub(super) files: Arc<Vec<FileDiff>>,
    rows: Vec<DiffRow>,
    list: ListState,
}

impl Default for DiffPanel {
    fn default() -> Self {
        Self {
            open: true,
            folder: None,
            epoch: 0,
            status: None,
            files: Arc::default(),
            rows: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, px(200.)),
        }
    }
}

/// Spans of one side of the file, so the other side cannot break its syntax.
fn side_spans(
    highlight: &Highlight,
    extension: &str,
    lines: &[proofview_core::domain::diff::Line],
    skipped: Kind,
) -> std::vec::IntoIter<LineSpans> {
    let text: String = lines
        .iter()
        .filter(|l| l.kind != skipped)
        .map(|l| format!("{}\n", l.text))
        .collect();
    highlight(extension, &text).into_iter()
}

/// Reads every change under `folder`; true when lines were left out. Blocking.
fn read_changes(
    git: &dyn Navigation,
    highlight: &Highlight,
    folder: &Path,
) -> Result<(Vec<FileDiff>, bool), String> {
    let changes = git.changes(folder).map_err(|e| e.to_string())?;
    let mut room = MAX_LINES;
    let mut cut = false;
    let mut files = Vec::new();
    for change in changes {
        let (mut lines, error) = match git.diff(folder, &change) {
            Ok(patch) => (parse(&patch), None),
            Err(e) => (Vec::new(), Some(e.to_string())),
        };
        let added = lines.iter().filter(|l| l.kind == Kind::Added).count();
        let removed = lines.iter().filter(|l| l.kind == Kind::Removed).count();
        cut |= lines.len() > room;
        lines.truncate(room);
        room -= lines.len();
        let extension = change
            .path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        let mut new = side_spans(highlight, extension, &lines, Kind::Removed);
        let mut old = side_spans(highlight, extension, &lines, Kind::Added);
        let lines = lines
            .into_iter()
            .map(|line| {
                let spans = match line.kind {
                    Kind::Removed => old.next(),
                    Kind::Added => new.next(),
                    // Unchanged lines and gaps are on both sides.
                    Kind::Context | Kind::Gap => {
                        old.next();
                        new.next()
                    }
                };
                let spans = fit(&line.text, vec![spans.unwrap_or_default()]);
                CodeLine {
                    kind: line.kind,
                    number: line.number,
                    styles: spans.first().map(line_highlights).unwrap_or_default(),
                    text: line.text.into(),
                }
            })
            .collect();
        files.push(FileDiff {
            path: change.path.display().to_string(),
            added,
            removed,
            lines,
            error,
        });
    }
    Ok((files, cut))
}

fn counts(added: usize, removed: usize) -> Div {
    row()
        .flex_none()
        .gap(px(6.))
        .when(added > 0, |el| {
            el.child(div().text_color(rgb(GREEN)).child(format!("+{added}")))
        })
        .when(removed > 0, |el| {
            el.child(div().text_color(rgb(RED)).child(format!("-{removed}")))
        })
}

impl ReviewView {
    /// Reads the changes of the selected terminal's folder again. The previous content
    /// stays on screen meanwhile, unless it belongs to another folder.
    pub(super) fn load_terminal_diff(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self
            .terminals
            .selected
            .and_then(|id| self.terminals.sessions.get(id))
            .map(|s| s.cwd.clone())
        else {
            return;
        };
        let diff = &mut self.terminals.diff;
        if !diff.open {
            return;
        }
        diff.epoch += 1;
        let epoch = diff.epoch;
        if diff.folder.as_ref() != Some(&folder) {
            diff.folder = Some(folder.clone());
            diff.status = None;
            diff.files = Arc::default();
            diff.rows.clear();
            diff.list.reset(0);
        }
        let git = self.services.navigation.clone();
        let highlight = self.services.highlight.clone();
        let job = cx
            .background_executor()
            .spawn(async move { read_changes(&*git, &highlight, &folder) });
        cx.spawn(async move |this, cx| {
            let read = job.await;
            this.update(cx, |v, cx| {
                if v.terminals.diff.epoch == epoch {
                    v.terminals.diff.show(read);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn terminal_diff_panel(&self, cx: &mut Context<Self>) -> Div {
        let diff = &self.terminals.diff;
        let message = match &diff.status {
            None => Some(tr("Consultando Git…", "Checking Git…").to_string()),
            Some(Err(e)) => Some(localize!(
                "No se pudo leer Git: {e}",
                "Could not read Git: {e}"
            )),
            Some(Ok(())) if diff.files.is_empty() => {
                Some(tr("Sin cambios", "No changes").to_string())
            }
            Some(Ok(())) => None,
        };
        let panel = div().flex().flex_col().min_w_0().min_h_0().bg(rgb(PANEL));
        match message {
            Some(message) => panel.child(div().p(px(12.)).text_color(rgb(MUTED)).child(message)),
            None => panel.child(
                list(
                    diff.list.clone(),
                    cx.processor(|v, i: usize, _, cx| v.diff_row(i, cx)),
                )
                .size_full(),
            ),
        }
    }

    fn diff_row(&self, index: usize, cx: &mut Context<Self>) -> gpui::AnyElement {
        let diff = &self.terminals.diff;
        let Some(&item) = diff.rows.get(index) else {
            return div().into_any_element();
        };
        let line = row().w_full().px(px(12.)).gap(px(8.));
        match item {
            DiffRow::Totals => {
                let added = diff.files.iter().map(|f| f.added).sum();
                let removed = diff.files.iter().map(|f| f.removed).sum();
                line.py(px(8.))
                    .child(localize!(
                        "{} archivos cambiados",
                        "{} files changed",
                        diff.files.len()
                    ))
                    .child(counts(added, removed))
                    .into_any_element()
            }
            DiffRow::Summary(f) => {
                let file = &diff.files[f];
                line.id(("diff-summary", f))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(SELECTED)))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        let diff = &v.terminals.diff;
                        if let Some(item_ix) = diff
                            .rows
                            .iter()
                            .position(|r| matches!(r, DiffRow::Title(t) if *t == f))
                        {
                            diff.list.scroll_to(ListOffset {
                                item_ix,
                                offset_in_item: px(0.),
                            });
                            cx.notify();
                        }
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(MUTED))
                            .child(file.path.clone()),
                    )
                    .child(counts(file.added, file.removed))
                    .into_any_element()
            }
            DiffRow::Title(f) => line
                .mt(px(12.))
                .py(px(6.))
                .border_t_1()
                .border_b_1()
                .border_color(rgb(LINE))
                .font_weight(FontWeight::SEMIBOLD)
                .child(div().min_w_0().child(diff.files[f].path.clone()))
                .into_any_element(),
            DiffRow::Code(f, l) => {
                let code = &diff.files[f].lines[l];
                if code.kind == Kind::Gap {
                    return line.text_color(rgb(MUTED)).child("⋯").into_any_element();
                }
                let (mark, color, background) = match code.kind {
                    Kind::Added => ("+", GREEN, 0x2ea04322),
                    Kind::Removed => ("-", RED, 0xf8514922),
                    _ => (" ", MUTED, 0),
                };
                div()
                    .w_full()
                    .flex()
                    .px(px(12.))
                    .gap(px(8.))
                    .bg(rgba(background))
                    .font_family(self.mono)
                    .child(
                        div()
                            .flex_none()
                            .w(px(36.))
                            .text_color(rgb(color))
                            .child(code.number.to_string()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(8.))
                            .text_color(rgb(color))
                            .child(mark),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            gpui::StyledText::new(code.text.clone())
                                .with_highlights(code.styles.clone()),
                        ),
                    )
                    .into_any_element()
            }
            DiffRow::Error(f) => line
                .text_color(rgb(AMBER))
                .child(diff.files[f].error.clone().unwrap_or_default())
                .into_any_element(),
            DiffRow::Cut => line
                .py(px(8.))
                .text_color(rgb(AMBER))
                .child(tr(
                    "El diff es muy largo: se muestra una parte.",
                    "The diff is too long: only part of it is shown.",
                ))
                .into_any_element(),
        }
    }
}

impl DiffPanel {
    fn show(&mut self, read: Result<(Vec<FileDiff>, bool), String>) {
        let top = self.list.logical_scroll_top();
        let (files, cut) = match read {
            Ok(read) => {
                self.status = Some(Ok(()));
                read
            }
            Err(e) => {
                self.status = Some(Err(e));
                (Vec::new(), false)
            }
        };
        let mut rows = Vec::new();
        if !files.is_empty() {
            rows.push(DiffRow::Totals);
            rows.extend((0..files.len()).map(DiffRow::Summary));
            for (f, file) in files.iter().enumerate() {
                rows.push(DiffRow::Title(f));
                rows.extend(file.error.is_some().then_some(DiffRow::Error(f)));
                rows.extend((0..file.lines.len()).map(|l| DiffRow::Code(f, l)));
            }
            rows.extend(cut.then_some(DiffRow::Cut));
        }
        self.files = Arc::new(files);
        self.list.splice(0..self.list.item_count(), rows.len());
        self.list.scroll_to(top);
        self.rows = rows;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proofview_core::ports::navigation::{Change, Hit};

    struct Fake;
    impl Navigation for Fake {
        fn files(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
            Ok(vec![])
        }
        fn search(&self, _: &Path, _: &[PathBuf], _: &str, _: usize) -> Vec<Hit> {
            vec![]
        }
        fn read(&self, _: &Path, _: &Path) -> io::Result<String> {
            Ok(String::new())
        }
        fn changes(&self, root: &Path) -> io::Result<Vec<Change>> {
            if root != Path::new("repo") {
                return Err(io::Error::other("not a git repository"));
            }
            Ok(["a.rs", "b.rs"]
                .map(|path| Change {
                    path: path.into(),
                    status: 'M',
                })
                .into())
        }
        fn diff(&self, _: &Path, change: &Change) -> io::Result<String> {
            if change.path == Path::new("b.rs") {
                return Err(io::Error::other("unreadable"));
            }
            Ok("@@ -1,2 +1,2 @@\n same\n-old\n+new\n".into())
        }
    }

    #[test]
    fn every_change_is_counted_and_a_failing_file_does_not_hide_the_rest() {
        let highlight: Highlight = Arc::new(|_, _| vec![]);
        let (files, cut) = read_changes(&Fake, &highlight, Path::new("repo")).unwrap();

        let seen: Vec<_> = files
            .iter()
            .map(|f| {
                (
                    f.path.as_str(),
                    f.added,
                    f.removed,
                    f.lines.len(),
                    f.error.is_some(),
                )
            })
            .collect();
        assert_eq!(seen, [("a.rs", 1, 1, 4, false), ("b.rs", 0, 0, 0, true)]);
        assert!(!cut);
        assert!(read_changes(&Fake, &highlight, Path::new("elsewhere")).is_err());
    }
}
