//! The changes of the visible terminal's folder, beside it. Read only. The list of files and
//! the diffs scroll on their own, under totals that stay put.
use super::*;
use gpui::{ListOffset, MouseButton, Pixels, Point, ScrollHandle, anchored, deferred, list};
use proofview_core::domain::diff::{FileOpen, open_file};
use proofview_core::ports::navigation::Change;

struct FileMenu {
    at: Point<Pixels>,
    folder: PathBuf,
    change: Change,
}
use proofview_core::domain::diff::{Kind, elide, is_elsewhere, is_generated, parse};
use proofview_core::ports::navigation::Navigation;
use std::collections::HashSet;

/// Enough to review a work in progress; a larger diff says it was cut.
const MAX_LINES: usize = 4000;
/// Height of one row of the file list.
const NAME_ROW: f32 = 22.;
/// Advance of one character of the panel's monospace text.
const CHAR: f32 = 7.3;
/// The diffs sit in a box slightly raised over the panel.
const RAISED: u32 = 0x161616;

pub(super) struct FileDiff {
    pub(super) path: String,
    /// Git's status letter.
    status: char,
    /// Listed last and folded away until asked for.
    generated: bool,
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

/// A row of the diffs; the file list scrolls on its own.
#[derive(Clone, Copy)]
enum DiffRow {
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
    cut: bool,
    rows: Vec<DiffRow>,
    list: ListState,
    names: ScrollHandle,
    /// The menu opened on a file, if any.
    menu: Option<FileMenu>,
    show_generated: bool,
    /// Paths of the files whose lines are folded.
    collapsed: HashSet<String>,
}

impl Default for DiffPanel {
    fn default() -> Self {
        Self {
            open: true,
            folder: None,
            epoch: 0,
            status: None,
            files: Arc::default(),
            cut: false,
            rows: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, px(200.)),
            names: ScrollHandle::new(),
            menu: None,
            show_generated: false,
            collapsed: HashSet::new(),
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
    let mut changes = git.changes(folder).map_err(|e| e.to_string())?;
    // Sources first: they get the room for lines.
    changes.sort_by_key(|c| is_generated(&c.path.to_string_lossy()));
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
        let path = change.path.display().to_string();
        files.push(FileDiff {
            generated: is_generated(&path),
            path,
            status: change.status,
            added,
            removed,
            lines,
            error,
        });
    }
    Ok((files, cut))
}

/// Rows of the file list: at most eight, about a third of a short panel, never more than
/// there are files.
fn list_rows(files: usize, panel_height: f32) -> usize {
    let room = (panel_height * 0.3 / NAME_ROW) as usize;
    files.min(room.clamp(3, 8))
}

/// Rows of the file list scrolled past the top and left under the bottom.
fn hidden_rows(files: usize, visible: usize, first: usize) -> (usize, usize) {
    let hidden = files.saturating_sub(visible);
    let above = first.min(hidden);
    (above, hidden - above)
}

fn counts(added: usize, removed: usize) -> Div {
    row()
        .flex_none()
        .justify_end()
        .gap(px(6.))
        .when(added > 0, |el| {
            el.child(div().text_color(rgb(GREEN)).child(format!("+{added}")))
        })
        .when(removed > 0, |el| {
            el.child(div().text_color(rgb(RED)).child(format!("-{removed}")))
        })
}

/// A path on one line: the folder in `folder` color, shortened from its start, and the file
/// name in full.
fn path_line(path: &str, width: f32, folder: u32, name: u32) -> Div {
    let shown = elide(path, (width / CHAR).max(0.) as usize);
    let at = shown.rfind('/').map_or(0, |slash| slash + 1);
    let (before, after) = shown.split_at(at);
    row()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .child(
            div()
                .flex_none()
                .text_color(rgb(folder))
                .child(before.to_string()),
        )
        .child(
            div()
                .flex_none()
                .text_color(rgb(name))
                .child(after.to_string()),
        )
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
            diff.names.set_offset(gpui::point(px(0.), px(0.)));
            diff.collapsed.clear();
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

    pub(super) fn terminal_diff_panel(
        &self,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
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
        let panel = div()
            .flex()
            .flex_col()
            .min_w_0()
            .min_h_0()
            .bg(rgb(PANEL))
            .font_family(self.mono)
            .text_size(px(12.));
        // Above any message: which folder this is matters with no changes too.
        let panel = panel.children(self.diff_folder(width));
        if let Some(message) = message {
            return panel.child(div().p(px(12.)).text_color(rgb(MUTED)).child(message));
        }
        let added = diff.files.iter().map(|f| f.added).sum();
        let removed = diff.files.iter().map(|f| f.removed).sum();
        panel
            .child(
                row()
                    .flex_none()
                    .px(px(12.))
                    .py(px(8.))
                    .gap(px(10.))
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(BLUE))
                            .child(localize!(
                                "{} archivos cambiados",
                                "{} files changed",
                                diff.files.len()
                            )),
                    )
                    .child(counts(added, removed)),
            )
            .child(self.diff_names(width, height, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .m(px(6.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(RAISED))
                    .relative()
                    .overflow_hidden()
                    .child(
                        list(
                            diff.list.clone(),
                            cx.processor(move |v, i: usize, _, cx| v.diff_row(i, width, cx)),
                        )
                        .size_full(),
                    )
                    .child(scrollbar::scrollbar(
                        "diff-bar",
                        scrollbar::Scrolled::Rows {
                            list: diff.list.clone(),
                            row: 18.,
                        },
                    )),
            )
    }

    pub(super) fn has_file_menu(&self) -> bool {
        self.terminals.diff.menu.is_some()
    }

    pub(super) fn close_file_menu(&mut self) {
        self.terminals.diff.menu = None;
    }

    fn open_file_menu(&mut self, file: usize, at: Point<Pixels>, cx: &mut Context<Self>) {
        let diff = &mut self.terminals.diff;
        diff.menu = diff
            .folder
            .as_ref()
            .zip(diff.files.get(file))
            .map(|(folder, file)| FileMenu {
                at,
                folder: folder.clone(),
                change: Change {
                    path: file.path.clone().into(),
                    status: file.status,
                },
            });
        cx.notify();
    }

    /// The menu of a file of the diff. Both entries act in the folder the diff was read from.
    pub(super) fn file_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let menu = self.terminals.diff.menu.as_ref()?;
        let open = open_file(
            &menu.folder,
            &menu.change.path,
            menu.change.status == 'D',
            self.root.as_deref(),
        );
        let entry = |id: &'static str, label: &'static str, on: bool| {
            div()
                .id(id)
                .px(px(14.))
                .py(px(6.))
                .text_color(rgb(if on { WHITE } else { MUTED }))
                .when(on, |el| el.cursor_pointer().hover(|s| s.bg(rgb(SELECTED))))
                .child(label)
        };
        let file = match open {
            FileOpen::Editor(_) => tr("Abrir archivo", "Open file"),
            FileOpen::ReadOnly => tr("Abrir archivo (solo lectura)", "Open file (read only)"),
            FileOpen::Deleted => tr("Abrir archivo (borrado)", "Open file (deleted)"),
        };
        let openable = open != FileOpen::Deleted;
        let (folder, change) = (menu.folder.clone(), menu.change.clone());
        let panel = div()
            .id("file-menu")
            .flex()
            .flex_col()
            .py(px(4.))
            .min_w(px(180.))
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(LINE))
            .rounded(px(6.))
            .text_size(px(12.))
            .occlude()
            .on_mouse_down_out(cx.listener(|v, _, _, cx| {
                v.terminals.diff.menu = None;
                cx.notify();
            }))
            .child(
                entry("menu-open-file", file, openable).when(openable, |el| {
                    let (folder, path) = (folder.clone(), change.path.clone());
                    el.on_click(cx.listener(move |v, _, _, cx| {
                        v.terminals.diff.menu = None;
                        v.open_diff_file(folder.clone(), path.clone(), cx);
                    }))
                }),
            )
            .child(
                entry("menu-open-diff", tr("Abrir diff", "Open diff"), true).on_click(cx.listener(
                    move |v, _, _, cx| {
                        v.terminals.diff.menu = None;
                        v.show_diff_in(folder.clone(), change.clone(), cx);
                    },
                )),
            );
        Some(deferred(
            anchored().position(menu.at).snap_to_window().child(panel),
        ))
    }

    /// The folder whose changes are shown, with a warning when it is not the open project.
    fn diff_folder(&self, width: f32) -> Option<Div> {
        let folder = self.terminals.diff.folder.as_deref()?;
        let named = |path: &Path| {
            path.file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned()
        };
        let name = named(folder);
        let full = elide(
            &folder.display().to_string(),
            ((width - 24.) / CHAR).max(0.) as usize,
        );
        let warning = self
            .root
            .as_deref()
            .filter(|root| is_elsewhere(folder, Some(root)))
            .map(|root| {
                let project = named(root);
                localize!(
                    "⚠ Cambios de {}: el proyecto abierto es {}",
                    "⚠ Changes from {} — the open project is {}",
                    name,
                    project
                )
            });
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .when_some(warning, |el, warning| {
                    el.child(
                        div()
                            .px(px(12.))
                            .py(px(4.))
                            .bg(rgb(AMBER))
                            .text_color(rgb(PAGE))
                            .font_weight(FontWeight::BOLD)
                            .child(warning),
                    )
                })
                .child(
                    row()
                        .px(px(12.))
                        .pt(px(6.))
                        .gap(px(8.))
                        .child(div().font_weight(FontWeight::BOLD).child(name.clone())),
                )
                .child(
                    div()
                        .px(px(12.))
                        .text_color(rgb(MUTED))
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .child(full),
                ),
        )
    }

    /// The changed files, in their own scroll, and the switch for the generated ones.
    fn diff_names(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let diff = &self.terminals.diff;
        let listed: Vec<usize> = (0..diff.files.len())
            .filter(|f| diff.show_generated || !diff.files[*f].generated)
            .collect();
        let generated = diff.files.iter().filter(|f| f.generated).count();
        let visible = list_rows(listed.len(), height);
        let first = (-f32::from(diff.names.offset().y) / NAME_ROW).max(0.) as usize;
        let (above, below) = hidden_rows(listed.len(), visible, first);
        let scrolls = listed.len() > visible;
        let rows = listed.iter().map(|&f| {
            let file = &diff.files[f];
            row()
                .id(("diff-summary", f))
                .flex_none()
                .h(px(NAME_ROW))
                .px(px(12.))
                .gap(px(8.))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(SELECTED)))
                .on_click(cx.listener(move |v, _, _, cx| v.jump_to_file(f, cx)))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |v, e: &gpui::MouseDownEvent, _, cx| {
                        v.open_file_menu(f, e.position, cx)
                    }),
                )
                .child(path_line(&file.path, width - 120., MUTED, WHITE))
                .child(counts(file.added, file.removed).w(px(80.)))
        });
        let note = |text: String| {
            div()
                .flex_none()
                .h(px(NAME_ROW))
                .px(px(12.))
                .text_color(rgb(MUTED))
                .child(text)
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .py(px(4.))
            // Both indicators keep their row while the list scrolls, so nothing jumps.
            .when(scrolls, |el| {
                el.child(note(if above > 0 {
                    localize!("↑ {} más arriba", "↑ {} more above", above)
                } else {
                    String::new()
                }))
            })
            .child(
                div()
                    .relative()
                    .flex_none()
                    .child(
                        div()
                            .id("diff-names")
                            .flex()
                            .flex_col()
                            .h(px(visible as f32 * NAME_ROW))
                            .overflow_y_scroll()
                            .track_scroll(&diff.names)
                            .children(rows),
                    )
                    .child(scrollbar::scrollbar(
                        "diff-names-bar",
                        scrollbar::Scrolled::Area(diff.names.clone()),
                    )),
            )
            .when(scrolls, |el| {
                el.child(note(if below > 0 {
                    localize!("↓ {} más abajo", "↓ {} more below", below)
                } else {
                    String::new()
                }))
            })
            .when(generated > 0, |el| {
                let text = if diff.show_generated {
                    localize!("{} generados (ocultar)", "{} generated (hide)", generated)
                } else {
                    localize!("{} generados (mostrar)", "{} generated (show)", generated)
                };
                el.child(
                    note(text)
                        .id("diff-generated")
                        .cursor_pointer()
                        .hover(|s| s.text_color(rgb(WHITE)))
                        .on_click(cx.listener(|v, _, _, cx| {
                            let diff = &mut v.terminals.diff;
                            diff.show_generated = !diff.show_generated;
                            diff.rebuild();
                            cx.notify();
                        })),
                )
            })
    }

    /// Scrolls the diffs to a file, unfolding it; the file list stays where it is.
    fn jump_to_file(&mut self, file: usize, cx: &mut Context<Self>) {
        let diff = &mut self.terminals.diff;
        let Some(path) = diff.files.get(file).map(|f| f.path.clone()) else {
            return;
        };
        if diff.collapsed.remove(&path) {
            diff.rebuild();
        }
        if let Some(item_ix) = diff
            .rows
            .iter()
            .position(|r| matches!(r, DiffRow::Title(t) if *t == file))
        {
            diff.list.scroll_to(ListOffset {
                item_ix,
                offset_in_item: px(0.),
            });
            cx.notify();
        }
    }

    fn diff_row(&self, index: usize, width: f32, cx: &mut Context<Self>) -> gpui::AnyElement {
        let diff = &self.terminals.diff;
        let Some(&item) = diff.rows.get(index) else {
            return div().into_any_element();
        };
        let line = row().w_full().px(px(10.)).gap(px(8.));
        match item {
            DiffRow::Title(f) => {
                let file = &diff.files[f];
                let folded = diff.collapsed.contains(&file.path);
                let path = file.path.clone();
                line.id(("diff-title", f))
                    .mt(px(10.))
                    .py(px(5.))
                    .border_t_1()
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(PANEL))
                    .font_weight(FontWeight::BOLD)
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(SELECTED)))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |v, e: &gpui::MouseDownEvent, _, cx| {
                            v.open_file_menu(f, e.position, cx)
                        }),
                    )
                    .on_click(cx.listener(move |v, _, _, cx| {
                        let diff = &mut v.terminals.diff;
                        if !diff.collapsed.remove(&path) {
                            diff.collapsed.insert(path.clone());
                        }
                        diff.rebuild();
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex_none()
                            .w(px(10.))
                            .text_color(rgb(MUTED))
                            .child(if folded { "›" } else { "⌄" }),
                    )
                    .child(path_line(&file.path, width - 150., BLUE, BLUE))
                    .child(counts(file.added, file.removed))
                    .into_any_element()
            }
            DiffRow::Code(f, l) => {
                let code = &diff.files[f].lines[l];
                if code.kind == Kind::Gap {
                    return line.text_color(rgb(MUTED)).child("⋯").into_any_element();
                }
                let (mark, color, background) = match code.kind {
                    Kind::Added => ("+", GREEN, 0x2ea0431c),
                    Kind::Removed => ("-", RED, 0xf851491c),
                    _ => (" ", MUTED, 0),
                };
                div()
                    .w_full()
                    .flex()
                    .px(px(6.))
                    .gap(px(6.))
                    .line_height(px(21.))
                    .bg(rgba(background))
                    .child(
                        div()
                            .flex_none()
                            .w(px(32.))
                            .flex()
                            .justify_end()
                            .text_color(rgb(if code.kind == Kind::Context {
                                MUTED
                            } else {
                                color
                            }))
                            .child(code.number.to_string()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(8.))
                            .text_color(rgb(color))
                            .child(mark),
                    )
                    // Its own column: wrapped text stays under the code.
                    .child(
                        div().flex_1().min_w_0().text_color(rgb(TEXT)).child(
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
    /// Both scroll positions stay where they were.
    fn show(&mut self, read: Result<(Vec<FileDiff>, bool), String>) {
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
        self.files = Arc::new(files);
        self.cut = cut;
        self.rebuild();
    }

    fn rebuild(&mut self) {
        let top = self.list.logical_scroll_top();
        let mut rows = Vec::new();
        for (f, file) in self.files.iter().enumerate() {
            if file.generated && !self.show_generated {
                continue;
            }
            rows.push(DiffRow::Title(f));
            if !self.collapsed.contains(&file.path) {
                rows.extend(file.error.is_some().then_some(DiffRow::Error(f)));
                rows.extend((0..file.lines.len()).map(|l| DiffRow::Code(f, l)));
            }
        }
        rows.extend(self.cut.then_some(DiffRow::Cut));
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

    struct Noisy;
    impl Navigation for Noisy {
        fn files(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
            Ok(vec![])
        }
        fn search(&self, _: &Path, _: &[PathBuf], _: &str, _: usize) -> Vec<Hit> {
            vec![]
        }
        fn read(&self, _: &Path, _: &Path) -> io::Result<String> {
            Ok(String::new())
        }
        fn changes(&self, _: &Path) -> io::Result<Vec<Change>> {
            Ok([".proofview/cache.json", "Cargo.lock", "src/a.rs"]
                .map(|path| Change {
                    path: path.into(),
                    status: '?',
                })
                .into())
        }
        fn diff(&self, _: &Path, _: &Change) -> io::Result<String> {
            Ok("+line\n".repeat(MAX_LINES))
        }
    }

    #[test]
    fn generated_files_come_last_are_counted_and_never_eat_the_room_of_sources() {
        let highlight: Highlight = Arc::new(|_, _| vec![]);
        let (files, cut) = read_changes(&Noisy, &highlight, Path::new("repo")).unwrap();

        let seen: Vec<_> = files
            .iter()
            .map(|f| (f.path.as_str(), f.generated, f.added, f.lines.len()))
            .collect();
        assert_eq!(
            seen,
            [
                ("src/a.rs", false, MAX_LINES, MAX_LINES),
                (".proofview/cache.json", true, MAX_LINES, 0),
                ("Cargo.lock", true, MAX_LINES, 0),
            ]
        );
        assert!(cut);
    }

    #[test]
    fn the_file_list_takes_at_most_eight_rows_and_less_on_short_windows() {
        assert_eq!(list_rows(29, 900.), 8);
        assert_eq!(list_rows(29, 400.), 5);
        assert_eq!(list_rows(29, 0.), 3);
        assert_eq!(list_rows(2, 900.), 2);
        assert_eq!(list_rows(0, 900.), 0);
    }

    #[test]
    fn rows_hidden_above_and_below_add_up_to_what_does_not_fit() {
        assert_eq!(hidden_rows(29, 8, 0), (0, 21));
        assert_eq!(hidden_rows(29, 8, 3), (3, 18));
        assert_eq!(hidden_rows(29, 8, 21), (21, 0));
        // An offset left over from a longer list.
        assert_eq!(hidden_rows(29, 8, 40), (21, 0));
        assert_eq!(hidden_rows(2, 2, 0), (0, 0));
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
