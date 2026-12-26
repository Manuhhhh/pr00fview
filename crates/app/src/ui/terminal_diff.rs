//! The changes of the visible terminal's folder, beside it. Read only. The list of files and
//! the diffs scroll on their own, under totals that stay put.
mod dots;
pub(super) use dots::digest;
mod preload;

use super::navigation::{Panel, git_missing_text};
use super::preferences_view::{segment, segments};
use super::settings::BesideView;
use super::*;
use crate::ui::theme::ink;
use crate::ui::theme::{self, Face};
use gpui::{ListOffset, MouseButton, Pixels, Point, ScrollHandle, list};
use pr00fview_core::domain::diff::{FileOpen, open_file};
use pr00fview_core::domain::dotenv::{is_dotenv, mask_diff};
use pr00fview_core::domain::highlight::language_name;
use pr00fview_core::domain::note::{Anchor, Pick, Side, Unpicked, pick};
use pr00fview_core::ports::navigation::Change;

struct FileMenu {
    at: Point<Pixels>,
    folder: PathBuf,
    change: Change,
}
use pr00fview_core::domain::diff::{Kind, elide, is_elsewhere, is_generated, parse};
use pr00fview_core::ports::navigation::Navigation;
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};

/// Enough to review a work in progress; a larger diff says it was cut.
const MAX_LINES: usize = 4000;
/// How often the diff on screen asks Git again.
const DIFF_POLL: std::time::Duration = std::time::Duration::from_secs(1);
/// Height of one row of the file list.
const NAME_ROW: f32 = 22.;
/// Advance of one character of the panel's monospace text.
const CHAR: f32 = 7.3;

/// How long the panel takes to come in or go out.
pub(super) const SLIDE: std::time::Duration = std::time::Duration::from_millis(180);

/// A place in the diffs: file, line within it, byte within the line. Ordered as displayed.
type Spot = (usize, usize, usize);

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
    /// The line of a `.env` file with its value covered.
    covered: Option<SharedString>,
    styles: Highlights,
}

impl CodeLine {
    fn shown(&self) -> SharedString {
        let covered = self.covered.as_ref().filter(|_| settings::env_hidden());
        covered.unwrap_or(&self.text).clone()
    }
}

/// A row of the diffs; the file list scrolls on its own.
#[derive(Clone, Copy)]
enum DiffRow {
    Title(usize),
    Code(usize, usize),
    Error(usize),
    /// A note of the user, under its lines.
    Note(u64),
    Cut,
}

/// What was on screen for a folder, kept so returning to it shows it at once.
struct Kept {
    status: Result<(), String>,
    files: Arc<Vec<FileDiff>>,
    cut: bool,
    missing: bool,
    seen: Option<u64>,
    collapsed: HashSet<String>,
    /// Order in which Git was last asked: the oldest is asked again first.
    read: u64,
}

/// What a read says, for the screen or to keep.
struct Shown {
    status: Result<(), String>,
    files: Vec<FileDiff>,
    cut: bool,
    missing: bool,
}

impl Shown {
    fn of(read: io::Result<(Vec<FileDiff>, bool)>) -> Self {
        let missing = read
            .as_ref()
            .is_err_and(|e| e.kind() == io::ErrorKind::Unsupported);
        let (status, (files, cut)) = match read {
            Ok(read) => (Ok(()), read),
            Err(e) => (Err(super::navigation::git_error(&e)), Default::default()),
        };
        Self {
            status,
            files,
            cut,
            missing,
        }
    }
}

pub(super) struct DiffPanel {
    dots: dots::Dots,
    pub(super) open: bool,
    /// The panel is on its way in or out: the terminal keeps its size until it arrives.
    pub(super) sliding: bool,
    /// Toggles so far: a slide ends only itself, and each one animates from its start.
    pub(super) slides: usize,
    /// Folder the content belongs to.
    folder: Option<PathBuf>,
    /// A folder outside the open project, and whether it is a worktree of its repository.
    kin: Option<(PathBuf, PathBuf, bool)>,
    /// The other folders already read, or preloaded.
    kept: HashMap<PathBuf, Kept>,
    /// Counts the reads kept.
    reads: u64,
    /// A background read of another folder is running.
    preloading: bool,
    /// Moves when the folder or the colors change: a background read begun before is dropped.
    generation: u64,
    epoch: u64,
    /// A read is running: the periodic one waits for it.
    loading: bool,
    /// Fingerprint of what Git answered last, so an unchanged folder is not redrawn.
    seen: Option<u64>,
    /// `None` while the first load of this folder runs.
    pub(super) status: Option<Result<(), String>>,
    pub(super) files: Arc<Vec<FileDiff>>,
    cut: bool,
    /// The folder has no repository: initializing one is offered.
    pub(super) missing: bool,
    rows: Vec<DiffRow>,
    list: ListState,
    names: ScrollHandle,
    /// The menu opened on a file, if any.
    menu: Option<FileMenu>,
    show_generated: bool,
    /// Paths of the files whose lines are folded.
    collapsed: HashSet<String>,
    /// Where the selected text starts and where the pointer left it.
    selection: Option<(Spot, Spot)>,
    /// The button is down on the diffs: moving extends the selection.
    selecting: bool,
    /// The notes whose text is in the folder, and those that a row shows.
    notes: Vec<(u64, Anchor)>,
    placed: HashSet<u64>,
}

impl Default for DiffPanel {
    fn default() -> Self {
        Self {
            dots: Default::default(),
            open: true,
            sliding: false,
            slides: 0,
            folder: None,
            kin: None,
            kept: HashMap::new(),
            reads: 0,
            preloading: false,
            generation: 0,
            epoch: 0,
            loading: false,
            seen: None,
            status: None,
            files: Arc::default(),
            cut: false,
            missing: false,
            rows: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, zpx(200.)),
            names: ScrollHandle::new(),
            menu: None,
            show_generated: false,
            collapsed: HashSet::new(),
            selection: None,
            selecting: false,
            notes: Vec::new(),
            placed: HashSet::new(),
        }
    }
}

/// Spans of one side of the file, so the other side cannot break its syntax.
fn side_spans(
    highlight: &Highlight,
    name: &str,
    lines: &[pr00fview_core::domain::diff::Line],
    skipped: Kind,
) -> std::vec::IntoIter<LineSpans> {
    let text: String = lines
        .iter()
        .filter(|l| l.kind != skipped)
        .map(|l| format!("{}\n", l.text))
        .collect();
    highlight(name, &text).into_iter()
}

/// What Git answered about a folder, before any of it is prepared for the screen.
type Answer = io::Result<Vec<(Change, io::Result<String>)>>;

/// Asks Git for every change under `folder` and its patch. Blocking.
fn ask_git(git: &dyn Navigation, folder: &Path) -> Answer {
    let mut changes = git.changes(folder)?;
    // Sources first: they get the room for lines.
    changes.sort_by_key(|c| is_generated(&c.path.to_string_lossy()));
    let patches = git.diffs(folder, &changes);
    Ok(changes.into_iter().zip(patches).collect())
}

fn fingerprint(answer: &Answer) -> u64 {
    let mut hasher = DefaultHasher::new();
    match answer {
        Ok(changes) => {
            for (change, patch) in changes {
                (&change.path, change.status).hash(&mut hasher);
                match patch {
                    Ok(patch) => (true, patch).hash(&mut hasher),
                    Err(e) => (false, e.to_string()).hash(&mut hasher),
                }
            }
        }
        Err(e) => (e.kind(), e.to_string()).hash(&mut hasher),
    }
    hasher.finish()
}

/// The files of an answer, ready to draw; true when lines were left out. Blocking.
fn prepare(highlight: &Highlight, answer: Answer) -> io::Result<(Vec<FileDiff>, bool)> {
    let mut room = MAX_LINES;
    let mut cut = false;
    let mut files = Vec::new();
    for (change, patch) in answer? {
        let (mut lines, error) = match patch {
            Ok(patch) => (parse(&patch), None),
            Err(e) => (Vec::new(), Some(e.to_string())),
        };
        let added = lines.iter().filter(|l| l.kind == Kind::Added).count();
        let removed = lines.iter().filter(|l| l.kind == Kind::Removed).count();
        // Before any line is left out: what closes a value may be among them.
        let mut covered = is_dotenv(&change.path).then(|| {
            let lines: Vec<_> = lines.iter().map(|l| (Some(l.kind), &*l.text)).collect();
            mask_diff(&lines).into_iter()
        });
        cut |= lines.len() > room;
        lines.truncate(room);
        room -= lines.len();
        let name = language_name(&change.path);
        let mut new = side_spans(highlight, name, &lines, Kind::Removed);
        let mut old = side_spans(highlight, name, &lines, Kind::Added);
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
                    covered: covered.as_mut().and_then(Iterator::next).map(Into::into),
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
    let room = (panel_height * 0.3 / zf(NAME_ROW)) as usize;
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
        .gap(zpx(6.))
        .when(added > 0, |el| {
            el.child(
                div()
                    .text_color(rgb(ink::green()))
                    .child(format!("+{added}")),
            )
        })
        .when(removed > 0, |el| {
            el.child(
                div()
                    .text_color(rgb(ink::red()))
                    .child(format!("-{removed}")),
            )
        })
}

/// A path on one line: the folder in `folder` color, shortened from its start, and the file
/// name in full.
fn path_line(path: &str, width: f32, folder: u32, name: u32) -> Div {
    let shown = elide(path, (width / zf(CHAR)).max(0.) as usize);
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
    pub(super) fn toggle_diff(&mut self, cx: &mut Context<Self>) {
        let diff = &mut self.terminals.diff;
        diff.open = !diff.open;
        diff.sliding = !crate::ui::settings::reduced_motion();
        diff.slides += 1;
        let slide = diff.slides;
        let arrived = cx.background_executor().timer(SLIDE);
        cx.spawn(async move |this, cx| {
            arrived.await;
            this.update(cx, |v, cx| {
                if v.terminals.diff.slides == slide {
                    v.terminals.diff.sliding = false;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        self.load_terminal_diff(cx);
        cx.notify();
    }

    /// Keeps the Git views and the file list up to date while other programs edit the files.
    pub(super) fn watch_git(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(DIFF_POLL).await;
                let looked = this.update(cx, |v, cx| {
                    if v.terminals.window_active {
                        v.poll_outside(cx);
                    }
                });
                if looked.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// Reads again what other programs, such as a terminal, may have changed.
    pub(super) fn poll_outside(&mut self, cx: &mut Context<Self>) {
        if self.terminals.shown && !self.terminals.diff.loading {
            self.read_terminal_diff(true, cx);
        }
        self.preload_diffs(cx);
        self.poll_git_changes(cx);
        self.poll_files(cx);
        // The branches the header and the terminals are named after.
        if !self.selector.reading {
            self.read_trees(true, cx);
        }
    }

    pub(super) fn load_terminal_diff(&mut self, cx: &mut Context<Self>) {
        self.read_terminal_diff(false, cx);
    }

    /// As [`Self::load_terminal_diff`] for another terminal on screen: what is in memory
    /// stays as it is unless Git answers something else.
    pub(super) fn follow_terminal_diff(&mut self, cx: &mut Context<Self>) {
        self.read_terminal_diff(true, cx);
    }

    /// With `only_news`, an answer equal to the last one is dropped unprepared.
    fn read_terminal_diff(&mut self, only_news: bool, cx: &mut Context<Self>) {
        let Some(folder) = self
            .terminals
            .selected
            .and_then(|id| self.terminals.sessions.get(id))
            .map(|s| s.cwd.clone())
        else {
            return;
        };
        self.load_other_files(cx);
        // The Git panel lists these too for a terminal of another worktree.
        let listed = self.nav.shows(Panel::Git) && self.other_tree().is_some();
        let diff = &mut self.terminals.diff;
        if !diff.open && !listed {
            return;
        }
        self.check_diff_kin(&folder, cx);
        let diff = &mut self.terminals.diff;
        diff.epoch += 1;
        diff.loading = true;
        let epoch = diff.epoch;
        let turned = diff.folder.as_ref() != Some(&folder);
        if turned {
            diff.turn_to(folder.clone());
            self.load_notes(&folder, cx);
            self.mark_notes();
            // Its project may not have been looked up yet.
            if self.tasks_view() {
                self.place_terminals(cx);
            }
        }
        let seen = self.terminals.diff.seen.filter(|_| only_news);
        let read = folder.clone();
        let git = self.services.navigation.clone();
        let highlight = self.services.highlight.clone();
        let job = cx.background_executor().spawn(async move {
            let answer = ask_git(&*git, &folder);
            let found = fingerprint(&answer);
            (seen != Some(found)).then(|| (found, prepare(&highlight, answer)))
        });
        cx.spawn(async move |this, cx| {
            let news = job.await;
            this.update(cx, |v, cx| {
                let diff = &mut v.terminals.diff;
                if diff.epoch != epoch {
                    return;
                }
                diff.loading = false;
                if let Some((found, answer)) = news {
                    diff.seen = Some(found);
                    let whole = answer.as_ref().is_ok_and(|(_, cut)| !cut);
                    let before = diff.paths();
                    diff.show(answer);
                    let now = diff.paths();
                    // One that could not be read whole does not say what was committed.
                    if whole {
                        v.close_settled_box(&read, &before, &now, cx);
                    }
                    v.follow_notes(&read, cx);
                    cx.notify();
                } else if turned {
                    v.follow_notes(&read, cx);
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
            _ if diff.missing => Some(git_missing_text().to_string()),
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
            .bg(rgb(ink::panel()))
            .font_family(self.mono)
            .text_size(zpx(12.))
            .children(self.beside_switch(cx));
        match self.beside_view() {
            BesideView::Diff => {}
            BesideView::Tasks => return panel.child(self.project_tasks(cx)),
            BesideView::Commands => return panel.child(self.commands_beside(cx)),
        }
        // Above any message: which folder this is matters with no changes too.
        let panel = panel.children(self.diff_folder(width));
        if let Some(message) = message {
            let init = diff
                .missing
                .then(|| self.init_git_button(diff.folder.clone(), cx));
            return panel
                .child(
                    div()
                        .p(zpx(12.))
                        .text_color(rgb(ink::muted()))
                        .child(message),
                )
                .children(init)
                .children(self.terminal_notes(cx));
        }
        let added = diff.files.iter().map(|f| f.added).sum();
        let removed = diff.files.iter().map(|f| f.removed).sum();
        panel
            .child(
                row()
                    .flex_none()
                    .px(zpx(12.))
                    .py(zpx(8.))
                    .gap(zpx(10.))
                    .border_b_1()
                    .border_color(rgb(ink::line()))
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(ink::blue()))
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
                self.text_surface(ink::raised(), div().flex_1().min_h_0())
                    .m(zpx(6.))
                    .rounded(zpx(6.))
                    .border_1()
                    .border_color(rgb(ink::line()))
                    .cursor_text()
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|v, _, _, _| v.terminals.diff.selecting = false),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|v, _, _, _| v.terminals.diff.selecting = false),
                    )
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
            .children(self.terminal_notes(cx))
    }

    /// Scrolls the diffs to the file at `path`.
    pub(super) fn jump_to_path(&mut self, path: &str, cx: &mut Context<Self>) {
        let files = &self.terminals.diff.files;
        if let Some(file) = files.iter().position(|f| f.path == path) {
            self.jump_to_file(file, cx);
        }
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
        let file = match open {
            FileOpen::Editor(_) => tr("Abrir archivo", "Open file"),
            FileOpen::ReadOnly => tr("Abrir archivo (solo lectura)", "Open file (read only)"),
            FileOpen::Deleted => tr("Abrir archivo (borrado)", "Open file (deleted)"),
        };
        let openable = open != FileOpen::Deleted;
        let (folder, change) = (menu.folder.clone(), menu.change.clone());
        let panel = menu_panel("file-menu")
            .on_mouse_down_out(cx.listener(|v, _, _, cx| {
                v.terminals.diff.menu = None;
                cx.notify();
            }))
            .child(
                menu_entry("menu-open-file", file, openable).when(openable, |el| {
                    let (folder, path) = (folder.clone(), change.path.clone());
                    el.on_click(cx.listener(move |v, _, _, cx| {
                        v.terminals.diff.menu = None;
                        v.open_diff_file(folder.clone(), path.clone(), cx);
                    }))
                }),
            )
            .child(
                menu_entry("menu-open-diff", tr("Abrir diff", "Open diff"), true).on_click(
                    cx.listener(move |v, _, _, cx| {
                        v.terminals.diff.menu = None;
                        v.show_diff_in(folder.clone(), change.clone(), cx);
                    }),
                ),
            );
        Some(context_menu(menu.at, panel))
    }

    /// Whether `folder` was found to be of something else than the project at `root`.
    pub(in crate::ui) fn diff_elsewhere(&self, folder: &Path, root: &Path) -> bool {
        let kin = self.terminals.diff.kin.as_ref();
        kin.is_some_and(|(f, r, same)| !same && f == folder && r == root)
    }

    /// Asks, once per folder and project, whether a folder outside the project is another
    /// worktree of it: its changes are the project's too.
    pub(in crate::ui) fn check_diff_kin(&mut self, folder: &Path, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let asked = self.terminals.diff.kin.as_ref();
        if !is_elsewhere(folder, Some(&root))
            || asked.is_some_and(|(f, r, _)| f == folder && r == &root)
        {
            return;
        }
        // Taken as the same until answered: a warning that flashes would say nothing.
        self.terminals.diff.kin = Some((folder.to_path_buf(), root.clone(), true));
        let worktrees = self.services.worktrees.clone();
        let (folder, at) = (folder.to_path_buf(), root.clone());
        let job = cx.background_executor().spawn(async move {
            let trees = worktrees.list(&folder).unwrap_or_default();
            (trees.iter().any(|t| at.starts_with(&t.folder)), folder)
        });
        cx.spawn(async move |this, cx| {
            let (same, folder) = job.await;
            this.update(cx, |v, cx| {
                let kin = &mut v.terminals.diff.kin;
                if let Some((f, r, known)) = kin
                    && *f == folder
                    && *r == root
                {
                    *known = same;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// The buttons that choose what the panel shows. None when the diff is all there is.
    fn beside_switch(&self, cx: &mut Context<Self>) -> Option<Div> {
        let tasks = crate::ui::ai::enabled(pr00fview_core::domain::agent::AiFeature::Agents);
        let chosen = self.beside_view();
        let button = |id, name, view: BesideView| {
            // An equal part of the panel each, whatever their words measure.
            segment(id, name, chosen == view)
                .flex_1()
                .flex()
                .justify_center()
                .gap(zpx(6.))
                .on_click(cx.listener(move |v, _, _, cx| v.choose_beside_view(view, cx)))
                .when(self.dotted(view), |el| {
                    let dot = div().flex_none().size(zpx(6.)).rounded_full();
                    el.child(row().child(dot.bg(rgb(ink::amber()))))
                })
        };
        let mut buttons = vec![button("beside-diff", "Diff", BesideView::Diff)];
        if tasks {
            let name = tr("Tareas", "Tasks");
            buttons.push(button("beside-tasks-switch", name, BesideView::Tasks));
        }
        if self.commands_viewable() {
            let name = tr("Comandos", "Commands");
            let mark = self.commands_mark();
            buttons.push(
                button("beside-commands-switch", name, BesideView::Commands).children(mark.map(
                    |mark| {
                        row().child(crate::ui::commands::mark_view(mark, "beside-commands-mark"))
                    },
                )),
            );
        }
        (buttons.len() > 1).then(|| {
            row()
                .flex_none()
                .px(zpx(12.))
                .pt(zpx(6.))
                .child(segments(buttons).flex_1())
        })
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
            ((width - zf(24.)) / zf(CHAR)).max(0.) as usize,
        );
        let warning = self
            .root
            .as_deref()
            .filter(|root| self.diff_elsewhere(folder, root))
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
                            .px(zpx(12.))
                            .py(zpx(4.))
                            // Worth knowing, not an alarm: the ⚠ already says it.
                            .bg(rgb(ink::selected()))
                            .text_color(rgb(ink::muted()))
                            .child(warning),
                    )
                })
                .child(
                    row()
                        .px(zpx(12.))
                        .pt(zpx(6.))
                        .gap(zpx(8.))
                        .child(div().font_weight(FontWeight::BOLD).child(name.clone())),
                )
                .child(
                    div()
                        .px(zpx(12.))
                        .text_color(rgb(ink::muted()))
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
        let first = (-f32::from(diff.names.offset().y) / zf(NAME_ROW)).max(0.) as usize;
        let (above, below) = hidden_rows(listed.len(), visible, first);
        let scrolls = listed.len() > visible;
        let rows = listed.iter().map(|&f| {
            let file = &diff.files[f];
            row()
                .id(("diff-summary", f))
                .flex_none()
                .h(zpx(NAME_ROW))
                .px(zpx(12.))
                .gap(zpx(8.))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ink::selected())))
                .on_click(cx.listener(move |v, _, _, cx| v.jump_to_file(f, cx)))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |v, e: &gpui::MouseDownEvent, _, cx| {
                        v.open_file_menu(f, e.position, cx)
                    }),
                )
                .child(path_line(
                    &file.path,
                    width - 120.,
                    ink::muted(),
                    ink::white(),
                ))
                .child(counts(file.added, file.removed).w(zpx(80.)))
        });
        let note = |text: String| {
            div()
                .flex_none()
                .h(zpx(NAME_ROW))
                .px(zpx(12.))
                .text_color(rgb(ink::muted()))
                .child(text)
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .py(zpx(4.))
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
                            .h(zpx(visible as f32 * NAME_ROW))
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
                        .hover(|s| s.text_color(rgb(ink::white())))
                        .on_click(cx.listener(|v, _, _, cx| {
                            let diff = &mut v.terminals.diff;
                            diff.show_generated = !diff.show_generated;
                            diff.rebuild();
                            cx.notify();
                        })),
                )
            })
    }

    /// A file of the Git panel: the diff beside the terminal opens at it.
    pub(super) fn show_change_beside(&mut self, file: usize, cx: &mut Context<Self>) {
        self.choose_beside_view(BesideView::Diff, cx);
        if !self.terminals.diff.open {
            self.toggle_diff(cx);
        }
        self.jump_to_file(file, cx);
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
        let line = row().w_full().px(zpx(10.)).gap(zpx(8.));
        match item {
            DiffRow::Title(f) => {
                let file = &diff.files[f];
                let folded = diff.collapsed.contains(&file.path);
                let path = file.path.clone();
                let title = line
                    .id(("diff-title", f))
                    .py(zpx(5.))
                    .border_t_1()
                    .border_b_1()
                    .border_color(rgb(ink::line()))
                    .bg(rgb(ink::panel()))
                    // Not the text color of the code around it.
                    .text_color(rgb(ink::text()))
                    .font_weight(FontWeight::BOLD)
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(ink::selected())))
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
                            .w(zpx(10.))
                            .text_color(rgb(ink::muted()))
                            .child(if folded { "›" } else { "⌄" }),
                    )
                    .child(path_line(
                        &file.path,
                        width - 150.,
                        ink::blue(),
                        ink::blue(),
                    ))
                    .child(counts(file.added, file.removed));
                // Padding, not a margin: the list leaves margins out of a row's height, and
                // the next row would be drawn over the title.
                div().w_full().pt(zpx(10.)).child(title).into_any_element()
            }
            DiffRow::Code(f, l) => {
                let code = &diff.files[f].lines[l];
                if code.kind == Kind::Gap {
                    let color = theme::legible(ink::muted(), theme::surface(ink::raised()));
                    return line.text_color(rgb(color)).child("⋯").into_any_element();
                }
                let (mark, color, background) = match code.kind {
                    Kind::Added => ("+", ink::green(), theme::editor().added),
                    Kind::Removed => ("-", ink::red(), theme::editor().removed),
                    _ => (" ", ink::muted(), 0),
                };
                // The signs stay visible on whatever background was chosen.
                let color = theme::legible(
                    color,
                    theme::blend(background, theme::surface(ink::raised())),
                );
                let mut styles = theme::recolored(code.styles.clone());
                if let Some(range) = diff.selected_in(f, l).filter(|r| !r.is_empty()) {
                    let selected = gpui::HighlightStyle {
                        background_color: Some(rgb(theme::editor().diff_selection).into()),
                        ..Default::default()
                    };
                    styles = gpui::combine_highlights(styles, [(range, selected)]).collect();
                }
                let text = gpui::StyledText::new(code.shown()).with_highlights(styles);
                // Filled while painting; the presses that read it come afterwards.
                let (pressed, dragged) = (text.layout().clone(), text.layout().clone());
                let focus = self.terminals.focus.clone();
                div()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |v, e: &gpui::MouseDownEvent, window, cx| {
                            // Keys stay with the terminal, which also copies this selection.
                            window.focus(&focus, cx);
                            window.prevent_default();
                            let at = pressed.index_for_position(e.position);
                            let at = at.unwrap_or_else(|nearest| nearest);
                            v.terminals.diff.select_from((f, l, at), e.click_count);
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(move |v, e: &gpui::MouseMoveEvent, _, cx| {
                        if v.terminals.diff.selecting && e.pressed_button == Some(MouseButton::Left)
                        {
                            let at = dragged.index_for_position(e.position);
                            let at = at.unwrap_or_else(|nearest| nearest);
                            v.terminals.diff.select_to((f, l, at));
                            cx.notify();
                        }
                    }))
                    .w_full()
                    .flex()
                    .px(zpx(6.))
                    .gap(zpx(6.))
                    .font_family(theme::family(Face::Text, self.mono))
                    .text_size(zpx(theme::text_size(12.)))
                    .line_height(zpx(theme::text_line(21.)))
                    .bg(rgba(background))
                    .child(
                        div()
                            .flex_none()
                            .w(zpx(theme::text_size(32.)))
                            .flex()
                            .justify_end()
                            .text_color(rgb(if code.kind == Kind::Context {
                                theme::editor().line_number
                            } else {
                                color
                            }))
                            .child(code.number.to_string()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(zpx(theme::text_size(8.)))
                            .text_color(rgb(color))
                            .child(mark),
                    )
                    // Its own column: wrapped text stays under the code.
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(rgb(theme::editor().text))
                            .child(text),
                    )
                    .into_any_element()
            }
            DiffRow::Error(f) => line
                .text_color(rgb(theme::legible(
                    ink::amber(),
                    theme::surface(ink::raised()),
                )))
                .child(diff.files[f].error.clone().unwrap_or_default())
                .into_any_element(),
            DiffRow::Note(id) => div()
                .w_full()
                .py(zpx(3.))
                .children(self.inline_note(id, cx))
                .into_any_element(),
            DiffRow::Cut => line
                .py(zpx(8.))
                .text_color(rgb(theme::legible(
                    ink::amber(),
                    theme::surface(ink::raised()),
                )))
                .child(tr(
                    "El diff es muy largo: se muestra una parte.",
                    "The diff is too long: only part of it is shown.",
                ))
                .into_any_element(),
        }
    }
}

impl FileDiff {
    /// The last line on screen of those a note is about.
    fn row_of(&self, note: &Anchor) -> Option<usize> {
        self.lines.iter().rposition(|line| {
            let on_side = match note.side {
                // An unchanged line carries its number in the new file.
                Side::Old => line.kind == Kind::Removed,
                Side::New => matches!(line.kind, Kind::Added | Kind::Context),
            };
            on_side && (note.first..=note.last()).contains(&line.number)
        })
    }
}

impl DiffPanel {
    pub(super) fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    pub(super) fn placed(&self) -> &HashSet<u64> {
        &self.placed
    }

    pub(super) fn set_notes(&mut self, notes: Vec<(u64, Anchor)>) {
        // Another text or state changes the height of its row too.
        if !notes.is_empty() || !self.notes.is_empty() {
            self.notes = notes;
            self.rebuild();
        }
    }

    /// The file and the whole lines the selection touches; a press alone is on its line.
    pub(super) fn chosen(&self) -> Option<Result<(String, Pick), Unpicked>> {
        let (anchor, head) = self.selection?;
        let (start, end) = (anchor.min(head), anchor.max(head));
        if start.0 != end.0 {
            return Some(Err(Unpicked::Nothing));
        }
        let file = self.files.get(start.0)?;
        // Dragged down to where a line begins: that line is not chosen.
        let last = if end.2 == 0 && end.1 > start.1 {
            end.1 - 1
        } else {
            end.1
        };
        let lines = file.lines.get(start.1..=last)?;
        let picked = pick(lines.iter().map(|l| (l.kind, l.number, &*l.text)));
        Some(picked.map(|pick| (file.path.clone(), pick)))
    }

    pub(super) fn list(&self) -> &ListState {
        &self.list
    }

    /// Keeps what the last folder showed and brings back what `folder` showed, if it was
    /// read before; Git is asked again either way.
    fn turn_to(&mut self, folder: PathBuf) {
        self.generation += 1;
        if let (Some(old), Some(status)) = (self.folder.take(), self.status.take()) {
            let kept = Kept {
                status,
                files: std::mem::take(&mut self.files),
                cut: self.cut,
                missing: self.missing,
                seen: self.seen,
                collapsed: std::mem::take(&mut self.collapsed),
                read: 0,
            };
            self.keep(old, kept);
        }
        let kept = self.kept.remove(&folder);
        self.folder = Some(folder);
        self.seen = kept.as_ref().and_then(|k| k.seen);
        self.cut = kept.as_ref().is_some_and(|k| k.cut);
        self.missing = kept.as_ref().is_some_and(|k| k.missing);
        (self.status, self.files, self.collapsed) = match kept {
            Some(k) => (Some(k.status), k.files, k.collapsed),
            None => Default::default(),
        };
        self.rows.clear();
        self.list.reset(0);
        self.names.set_offset(gpui::point(px(0.), px(0.)));
        self.clear_selection();
        if self.status.is_some() {
            self.rebuild();
        }
    }

    /// Both scroll positions stay where they were.
    fn paths(&self) -> std::collections::HashSet<String> {
        self.files.iter().map(|f| f.path.clone()).collect()
    }

    fn show(&mut self, read: io::Result<(Vec<FileDiff>, bool)>) {
        let selected = self.selected_text();
        let shown = Shown::of(read);
        self.status = Some(shown.status);
        self.missing = shown.missing;
        self.files = Arc::new(shown.files);
        self.cut = shown.cut;
        self.rebuild();
        // A selection outlives a reload only while it still covers the same text.
        if self.selected_text() != selected {
            self.clear_selection();
        }
    }

    /// A press at `at`: a double click takes the word there, a single one starts a drag.
    pub(super) fn select_from(&mut self, at: Spot, clicks: usize) {
        self.selecting = clicks < 2;
        let (file, line, offset) = at;
        self.selection = Some((at, at));
        if clicks > 1
            && let Some(code) = self.files.get(file).and_then(|f| f.lines.get(line))
        {
            let mut word = pr00fview_core::domain::buffer::Buffer::new(code.text.to_string());
            word.select_word(offset);
            let word = word.selection();
            self.selection = Some(((file, line, word.start), (file, line, word.end)));
        }
    }

    pub(super) fn select_to(&mut self, at: Spot) {
        if self.selecting
            && let Some((_, head)) = &mut self.selection
        {
            *head = at;
        }
    }

    pub(super) fn has_selection(&self) -> bool {
        self.selection.is_some()
    }

    /// Some text is marked, not just a line clicked.
    pub(super) fn shows_selection(&self) -> bool {
        self.selection.is_some_and(|(from, to)| from != to)
    }

    pub(super) fn clear_selection(&mut self) {
        self.selection = None;
        self.selecting = false;
    }

    /// The bytes of a line that are selected.
    fn selected_in(&self, file: usize, line: usize) -> Option<std::ops::Range<usize>> {
        let (anchor, head) = self.selection?;
        let (start, end) = (anchor.min(head), anchor.max(head));
        let here = (file, line);
        if start == end || here < (start.0, start.1) || here > (end.0, end.1) {
            return None;
        }
        // A reload may have changed the line: an old offset can fall inside a character.
        let text = &self.files.get(file)?.lines.get(line)?.text;
        let length = text.len();
        let from = if here == (start.0, start.1) {
            text.floor_char_boundary(start.2)
        } else {
            0
        };
        let to = if here == (end.0, end.1) {
            text.floor_char_boundary(end.2)
        } else {
            length
        };
        Some(from..to)
    }

    /// The selected code as it reads on screen: folded files and gaps are left out.
    pub(super) fn selected_text(&self) -> Option<String> {
        let lines: Vec<&str> = self
            .rows
            .iter()
            .filter_map(|row| match *row {
                DiffRow::Code(f, l) => {
                    let code = &self.files[f].lines[l];
                    let range = self.selected_in(f, l)?;
                    (code.kind != Kind::Gap).then(|| &code.text[range])
                }
                _ => None,
            })
            .collect();
        Some(lines.join("\n")).filter(|text| !text.is_empty())
    }

    fn rebuild(&mut self) {
        let top = self.list.logical_scroll_top();
        let mut rows = Vec::new();
        let mut placed = HashSet::new();
        for (f, file) in self.files.iter().enumerate() {
            if file.generated && !self.show_generated {
                continue;
            }
            rows.push(DiffRow::Title(f));
            if !self.collapsed.contains(&file.path) {
                rows.extend(file.error.is_some().then_some(DiffRow::Error(f)));
                let mut notes: Vec<_> = self
                    .notes
                    .iter()
                    .filter(|(_, anchor)| anchor.file == file.path)
                    .filter_map(|(id, anchor)| Some((file.row_of(anchor)?, *id)))
                    .collect();
                notes.sort_unstable();
                let mut notes = notes.into_iter().peekable();
                for l in 0..file.lines.len() {
                    rows.push(DiffRow::Code(f, l));
                    while let Some((_, id)) = notes.next_if(|(at, _)| *at == l) {
                        rows.push(DiffRow::Note(id));
                        placed.insert(id);
                    }
                }
            }
        }
        rows.extend(self.cut.then_some(DiffRow::Cut));
        self.list.splice(0..self.list.item_count(), rows.len());
        self.list.scroll_to(top);
        self.rows = rows;
        self.placed = placed;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pr00fview_core::ports::navigation::Hit;

    fn read_changes(
        git: &dyn Navigation,
        highlight: &Highlight,
        folder: &Path,
    ) -> io::Result<(Vec<FileDiff>, bool)> {
        prepare(highlight, ask_git(git, folder))
    }

    struct Fake;
    impl Navigation for Fake {
        fn files(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
            Ok(vec![])
        }
        fn search(&self, _: &Path, _: &[PathBuf], _: &str) -> Vec<Hit> {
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
        fn search(&self, _: &Path, _: &[PathBuf], _: &str) -> Vec<Hit> {
            vec![]
        }
        fn read(&self, _: &Path, _: &Path) -> io::Result<String> {
            Ok(String::new())
        }
        fn changes(&self, _: &Path) -> io::Result<Vec<Change>> {
            Ok([".pr00fview/cache.json", "Cargo.lock", "src/a.rs"]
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
                (".pr00fview/cache.json", true, MAX_LINES, 0),
                ("Cargo.lock", true, MAX_LINES, 0),
            ]
        );
        assert!(cut);
    }

    #[test]
    fn a_selection_copies_the_dragged_text_and_a_double_click_its_word() {
        let highlight: Highlight = Arc::new(|_, _| vec![]);
        let mut panel = DiffPanel::default();
        panel.show(read_changes(&Fake, &highlight, Path::new("repo")));
        assert_eq!(panel.selected_text(), None);

        // Dragged upwards, from the middle of "new" back to the middle of "same".
        panel.select_from((0, 3, 2), 1);
        panel.select_to((0, 1, 2));
        assert_eq!(panel.selected_text().as_deref(), Some("me\nold\nne"));
        assert_eq!(panel.selected_in(0, 1), Some(2..4));
        assert_eq!(panel.selected_in(0, 2), Some(0..3));
        assert_eq!(panel.selected_in(0, 3), Some(0..2));
        assert_eq!(panel.selected_in(1, 0), None);

        // A click alone selects nothing.
        panel.select_from((0, 2, 1), 1);
        assert_eq!(panel.selected_text(), None);

        // A double click takes the word, and moving the pressed pointer keeps it.
        panel.select_from((0, 2, 1), 2);
        panel.select_to((0, 3, 3));
        assert_eq!(panel.selected_text().as_deref(), Some("old"));

        // Reading the same changes again keeps it; a folded file has nothing to copy.
        panel.show(read_changes(&Fake, &highlight, Path::new("repo")));
        assert_eq!(panel.selected_text().as_deref(), Some("old"));
        panel.collapsed.insert("a.rs".into());
        panel.rebuild();
        assert_eq!(panel.selected_text(), None);
    }

    #[test]
    fn a_value_of_several_lines_is_covered_in_every_line_of_a_diff() {
        let highlight: Highlight = Arc::new(|_, _| vec![]);
        let read = |path: &str| {
            let change = Change {
                path: path.into(),
                status: 'M',
            };
            let patch = "@@ -4,2 +4,3 @@ KEY=v\n A=1\n+AbC9==\n end\"\n";
            let (files, _) = prepare(&highlight, Ok(vec![(change, Ok(patch.into()))])).unwrap();
            let lines = files[0].lines.iter();
            lines.map(|l| l.shown().to_string()).collect::<Vec<_>>()
        };
        assert_eq!(read(".env"), ["", "***", "******", "****"]);
        assert_eq!(read("a.txt"), ["", "A=1", "AbC9==", "end\""]);
    }

    #[test]
    fn an_accented_edit_under_a_selection_drops_it_instead_of_crashing() {
        let highlight: Highlight = Arc::new(|_, _| vec![]);
        let read = |patch: &str| {
            let change = Change {
                path: "a.rs".into(),
                status: 'M',
            };
            prepare(&highlight, Ok(vec![(change, Ok(patch.to_string()))]))
        };
        let mut panel = DiffPanel::default();
        panel.show(read("@@ -1 +1 @@\n+abcdef\n"));
        let line = panel.files[0]
            .lines
            .iter()
            .position(|l| &*l.text == "abcdef");
        let line = line.expect("the added line");
        panel.select_from((0, line, 1), 1);
        panel.select_to((0, line, 4));
        assert_eq!(panel.selected_text().as_deref(), Some("bcd"));

        panel.show(read("@@ -1 +1 @@\n+\u{e9}xito\n"));
        assert_eq!(panel.selected_text(), None);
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
