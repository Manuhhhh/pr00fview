//! The Git panel: the changes of the index and of the working tree, and in the centre one
//! scroll with the comparison of every one of them.
//!
//! Each file is a section: a header and, below it, an editor holding the new side, which
//! also paints the old one. The section of the file being edited shows the draft of the
//! normal editor instead, so both are one text with one cursor and one undo history; every
//! other side is read-only. Only the rows near the viewport are read, laid out and painted.
use super::super::aligned::{Aligned, Side, covered_lines};
use super::super::editor::{Colors, FoldClicked, Placed, Pressed, column_room, wrap_columns};
use super::super::{scrollbar, settings};
use super::*;
use super::{history, pulls};
use crate::ui::notes::Place;
use crate::ui::theme::ink;
use crate::ui::theme::{self, Face};
use crate::ui::windows::{WindowRef, unsaved_dot};
use gpui::{AnyElement, ScrollHandle, Stateful, rgba};
use pr00fview_core::domain::compare::{
    Row, Shown, align, change_line, counts as row_counts, fold, follow, line_in, runs, section_at,
    unified,
};
use pr00fview_core::domain::diff::{PatchKind, PatchLine, patch_view};
use pr00fview_core::domain::highlight::language_name;
use pr00fview_core::domain::note::{Pick, Side as NoteSide};
use pr00fview_core::domain::wrap::{Rows, comparison_rows};
use pr00fview_core::ports::git::{Block, Entry, Group, Sides, Status};
use std::{
    cell::Cell,
    collections::{BTreeSet, HashSet},
    rc::Rc,
};

/// Height of a row of code, the same the editor paints.
/// Height of a row of a comparison, in designed pixels.
fn row_height() -> f32 {
    theme::text_line(23.)
}
/// Height of the header of a file.
const HEADER: f32 = 58.;
/// Unchanged rows kept around a change.
const CONTEXT: usize = 3;
/// Quiet time after the last edit before the draft is compared again.
const COMPARE_DEBOUNCE: Duration = Duration::from_millis(150);
/// Assumed height of the scroll before it was ever painted.
const VIEWPORT: f32 = 800.;
/// Narrower than this, one column unless two are asked for.
const NARROW: f32 = 900.;

/// What lines wrap to: the width of the scroll and of one character; `None` does not wrap.
type Wrap = Option<(f32, f32)>;

/// A change: a partially staged file has one per group.
pub(in crate::ui) type Key = (Group, PathBuf);

fn key(entry: &Entry) -> Key {
    (entry.group, entry.path.clone())
}

/// Whether the new side is a working file that can be edited.
fn working(entry: &Entry) -> bool {
    matches!(entry.group, Group::Unstaged | Group::Untracked) && entry.status != 'D'
}

#[derive(Default)]
pub(super) struct GitState {
    pub(super) status: Status,
    /// `None` until the first read answers.
    pub(super) read: Option<Result<(), String>>,
    /// The last read found no repository: initializing one is offered.
    pub(super) missing: bool,
    pub(super) epoch: u64,
    /// The file in view, marked in the list and opened again next time.
    pub(super) selected: Option<Key>,
    pub(super) view: Option<GitView>,
    /// The next read opens the comparison even with none open.
    open_next: bool,
    /// Chosen with the mode button; `None` follows the width.
    pub(super) one_column: Option<bool>,
    pub(super) views: u64,
    list: ScrollHandle,
    /// The marked row must be scrolled into the list.
    reveal: Cell<bool>,
    /// A write and the read after it are running: the list does not take another.
    pub(super) writing: bool,
    /// The list is being read to see whether the disk changed it.
    polling: bool,
    /// The commit just made, offered to be copied.
    pub(super) committed: Option<String>,
    /// A push is on its way; staging and committing go on meanwhile.
    pub(super) publishing: bool,
    /// The last push ended without knowing whether the remote has the commit.
    pub(super) unconfirmed: bool,
    /// Publish the commit just made once the list shows it.
    pub(super) publish_next: bool,
    pub(super) history: history::HistoryState,
    pub(super) pulls: pulls::PullsState,
}

/// A file of a comparison, and a line of it when there is one to show.
#[derive(Debug, Clone)]
pub(super) struct Goto {
    pub(super) file: PathBuf,
    /// The number of the line, and whether it is of the old side.
    pub(super) line: Option<(usize, bool)>,
}

impl Goto {
    /// Whether `path`, named from the open folder `root`, is that file. A comment names it
    /// from the top of the repository, which may be above the folder.
    pub(super) fn is(&self, root: &Path, path: &Path) -> bool {
        let mut above = self.file.as_path();
        for _ in path.components() {
            above = above.parent().unwrap_or(Path::new(""));
        }
        self.file.ends_with(path) && root.ends_with(above)
    }
}

pub(super) struct GitView {
    pub(super) sections: Vec<Section>,
    /// Set when it shows a commit instead of the changes.
    pub(super) commit: Option<history::Opened>,
    pub(super) scroll: ScrollHandle,
    /// The change whose working file is the one being edited.
    pub(super) editing: Option<Key>,
    /// The user accepted dropping a modified draft for `editing`.
    replace: bool,
    /// The document asked for and not yet open.
    opening: Option<PathBuf>,
    /// Where the cursor goes, and takes the keyboard, once the document is open.
    pressed: Option<(Key, usize)>,
    focus_draft: bool,
    split: bool,
    wrap: Wrap,
    /// Tells answers for this view from those for an earlier one.
    id: u64,
    tickets: u64,
    compare: u64,
    /// Where to show it, until that file is read.
    pub(super) goto: Option<Goto>,
}

pub(super) struct Section {
    pub(super) entry: Entry,
    pub(super) body: Body,
    /// What is shown, if anything, has to be read again.
    stale: bool,
    ticket: u64,
}

pub(super) enum Body {
    Pending,
    /// What is not two texts: the patch as Git writes it, and that of a `.env` file with its
    /// values covered.
    Patch(Rc<Vec<PatchLine>>, Option<Rc<Vec<PatchLine>>>),
    Text(Box<Text>),
}

pub(super) struct Text {
    old: Arc<String>,
    side: Rc<Side>,
    modes: Option<(String, String)>,
    /// Holds the new side as last read; never edited.
    pub(super) editor: Entity<Editor>,
    /// Two-column rows, and the same ones as laid out in the current mode.
    pub(super) rows: Vec<Row>,
    mode_rows: Vec<Row>,
    /// The new text `rows` line up with.
    new: String,
    /// New lines whose fold was opened.
    expanded: BTreeSet<usize>,
    pub(super) aligned: Rc<Aligned>,
    /// Cells a line wraps at, 0 when it does not, and the screen rows each row then takes.
    columns: usize,
    screen: Option<Rows>,
    cursor: usize,
}

impl Text {
    fn lay(&mut self, split: bool, wrap: Wrap) {
        self.mode_rows = if split {
            self.rows.clone()
        } else {
            unified(&self.rows)
        };
        let shown = fold(&self.mode_rows, CONTEXT, &self.expanded);
        self.aligned = Rc::new(Aligned::new(
            &self.mode_rows,
            shown,
            split,
            self.side.clone(),
        ));
        let new: Vec<&str> = self.new.split('\n').collect();
        let old = &self.side.lines;
        self.columns = wrap.map_or(0, |(width, advance)| {
            let numbered = new.len().max(old.len());
            wrap_columns(column_room(width, split, numbered), advance)
        });
        self.screen = (self.columns > 0).then(|| {
            comparison_rows(
                &self.aligned.shown,
                split,
                |n| old.get(n).map_or("", |l| l.as_ref()),
                |n| new.get(n).copied().unwrap_or(""),
                self.columns,
            )
        });
    }

    fn screen_rows(&self) -> usize {
        self.screen
            .as_ref()
            .map_or(self.aligned.shown.len(), Rows::total)
    }

    /// The first screen row of visual row `visual`.
    fn first_screen(&self, visual: usize) -> usize {
        self.screen.as_ref().map_or(visual, |r| r.first(visual))
    }

    /// The visual row on screen row `screen`.
    fn visual_at(&self, screen: usize) -> usize {
        self.screen.as_ref().map_or(screen, |r| r.at(screen).0)
    }

    /// The index in the laid out rows of visual row `visual`.
    fn row_at(&self, visual: usize) -> usize {
        self.aligned
            .shown
            .iter()
            .take(visual)
            .map(|s| match s {
                Shown::Row(_) => 1,
                Shown::Fold { len, .. } => *len,
            })
            .sum()
    }
}

impl Section {
    /// A section still to be read.
    pub(super) fn unread(entry: Entry) -> Self {
        Self {
            entry,
            body: Body::Pending,
            stale: true,
            ticket: 0,
        }
    }

    fn rows(&self) -> usize {
        match &self.body {
            // A guess from what Git counted; the scroll is corrected when it is read.
            Body::Pending => {
                let (added, removed) = self.entry.lines.unwrap_or_default();
                (added.saturating_add(removed) as usize)
                    .saturating_add(2 * CONTEXT)
                    .min(40)
            }
            Body::Patch(lines, _) => lines.len(),
            Body::Text(text) => text.screen_rows(),
        }
    }

    /// Room under the rows for the sideways scrollbar.
    fn bar(&self) -> f32 {
        match &self.body {
            Body::Text(text) if text.columns == 0 => zf(scrollbar::WIDTH),
            _ => 0.,
        }
    }

    pub(super) fn height(&self) -> f32 {
        zf(HEADER) + self.rows() as f32 * zf(row_height()) + self.bar()
    }
}

impl GitView {
    /// A comparison with nothing in it yet.
    pub(super) fn new(split: bool, id: u64) -> Self {
        Self {
            sections: Vec::new(),
            commit: None,
            scroll: ScrollHandle::new(),
            editing: None,
            replace: false,
            opening: None,
            pressed: None,
            focus_draft: false,
            split,
            wrap: None,
            id,
            tickets: 0,
            compare: 0,
            goto: None,
        }
    }

    fn heights(&self) -> Vec<f32> {
        self.sections.iter().map(Section::height).collect()
    }

    pub(super) fn position(&self, of: &Key) -> Option<usize> {
        self.sections
            .iter()
            .position(|s| s.entry.group == of.0 && s.entry.path == of.1)
    }

    /// Distance from the top of the content to section `at`.
    pub(super) fn top(&self, at: usize) -> f32 {
        self.sections[..at].iter().map(Section::height).sum()
    }

    pub(super) fn offset(&self) -> f32 {
        -f32::from(self.scroll.offset().y)
    }

    fn set_offset(&self, y: f32) {
        self.scroll
            .set_offset(gpui::point(self.scroll.offset().x, px(-y.max(0.))));
    }

    fn viewport(&self) -> f32 {
        let height = f32::from(self.scroll.bounds().size.height);
        if height > 0. { height } else { VIEWPORT }
    }

    /// For each section, whether any of it lies within `margin` of the viewport.
    fn near(&self, margin: f32) -> Vec<bool> {
        let mut top = -self.offset();
        self.sections
            .iter()
            .map(|section| {
                let bottom = top + section.height();
                let near = top < self.viewport() + margin && bottom > -margin;
                top = bottom;
                near
            })
            .collect()
    }

    /// The section at the top of the viewport.
    pub(super) fn in_view(&self) -> Option<&Section> {
        let (at, _) = section_at(&self.heights(), self.offset() + 1.);
        self.sections.get(at)
    }

    /// Changes section heights while what is on screen stays where it is.
    fn anchored(&mut self, change: impl FnOnce(&mut Self)) {
        let (at, within) = section_at(&self.heights(), self.offset());
        let anchor = self.sections.get(at).map(|s| key(&s.entry));
        // Inside the rows, the same row stays at the top however many screen rows the
        // ones above it now take.
        let below = within - zf(HEADER);
        let row = match self.sections.get(at).map(|s| &s.body) {
            Some(Body::Text(text)) if below >= 0. => {
                let visual = text.visual_at((below / zf(row_height())) as usize);
                Some((
                    visual,
                    below - text.first_screen(visual) as f32 * zf(row_height()),
                ))
            }
            _ => None,
        };
        change(self);
        if let Some(at) = anchor.and_then(|k| self.position(&k)) {
            let within = match (&self.sections[at].body, row) {
                (Body::Text(text), Some((visual, rest))) => {
                    zf(HEADER) + text.first_screen(visual) as f32 * zf(row_height()) + rest
                }
                _ => within,
            };
            self.set_offset(self.top(at) + within);
        }
    }

    pub(super) fn lay_all(&mut self, split: bool, wrap: Wrap) {
        self.anchored(|view| {
            (view.split, view.wrap) = (split, wrap);
            for section in &mut view.sections {
                if let Body::Text(text) = &mut section.body {
                    text.lay(split, wrap);
                }
            }
        });
    }

    /// Keeps the same rows in view when everything is drawn `ratio` times as big.
    pub(super) fn rescale(&self, ratio: f32) {
        self.set_offset(self.offset() * ratio);
    }
}

/// What a background read brings for one section.
enum Read {
    Patch(Vec<PatchLine>, Option<Vec<PatchLine>>),
    Text {
        sides: Box<Sides>,
        new: String,
        rows: Vec<Row>,
        old_spans: Vec<LineSpans>,
        new_spans: Vec<LineSpans>,
    },
}

fn group_label(group: Group) -> &'static str {
    match group {
        Group::Conflict => tr("Conflictos", "Conflicts"),
        Group::Staged => tr("Preparados", "Staged"),
        Group::Unstaged => tr("Sin preparar", "Unstaged"),
        Group::Untracked => tr("Nuevos", "New"),
        Group::Committed => "Commit",
    }
}

fn counts(entry: &Entry) -> Div {
    let (added, removed) = entry.lines.unwrap_or_default();
    row()
        .flex_none()
        .ml_auto()
        .gap(zpx(6.))
        .text_size(zpx(12.))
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
                    .child(format!("−{removed}")),
            )
        })
}

fn title(entry: &Entry) -> String {
    match &entry.old_path {
        Some(old) => format!("{} → {}", old.display(), entry.path.display()),
        None => entry.path.display().to_string(),
    }
}

impl ReviewView {
    /// A comparison covers the code: nothing typed or saved may reach a hidden editor.
    pub(in crate::ui) fn git_view_shown(&self) -> bool {
        self.nav.shows(Panel::Git) && self.nav.git.view.is_some()
    }

    /// The changes compared on screen; `None` without a comparison.
    pub(in crate::ui) fn compared(&self) -> Option<impl Iterator<Item = &Entry>> {
        let view = self
            .nav
            .git
            .view
            .as_ref()
            .filter(|_| self.git_view_shown())?;
        Some(view.sections.iter().map(|s| &s.entry))
    }

    fn full_path(&self, path: &Path) -> Option<PathBuf> {
        self.root.as_ref().map(|root| root.join(path))
    }

    /// Whether section `at` shows the draft of the editor.
    pub(super) fn git_drafted(&self, at: usize) -> bool {
        let Some(view) = &self.nav.git.view else {
            return false;
        };
        let Some(section) = view.sections.get(at) else {
            return false;
        };
        let full = self.full_path(&section.entry.path);
        matches!(section.body, Body::Text(_))
            && view.editing.as_ref() == Some(&key(&section.entry))
            && self.editor.as_ref().map(|d| &d.path) == full.as_ref()
    }

    fn drafted_section(&self) -> Option<usize> {
        let view = self.nav.git.view.as_ref()?;
        let at = view.position(view.editing.as_ref()?)?;
        self.git_drafted(at).then_some(at)
    }

    /// The draft is on screen inside the comparison: editing and saving reach it.
    pub(in crate::ui) fn git_edits_draft(&self) -> bool {
        !self.terminals.shown
            && self.git_view_shown()
            && self.drafted_section().is_some_and(|at| {
                let view = self.nav.git.view.as_ref();
                view.is_some_and(|view| view.near(0.)[at])
            })
    }

    /// Reads the repository and shows the last chosen change, or the first one.
    pub(in crate::ui) fn open_git(&mut self, cx: &mut Context<Self>) {
        // The history has no comparison to open by itself.
        self.nav.git.open_next = self.git_tab() == settings::GitTab::Changes;
        if self.git_tab() == settings::GitTab::Pulls && self.nav.git.pulls.listed.is_none() {
            self.load_pulls(false, cx);
        }
        self.load_changes(cx);
    }

    /// Reads again while the panel is the one shown.
    /// Has the comparisons on show read again, and so colored again.
    pub(in crate::ui) fn git_recolor(&mut self) {
        if let Some(view) = &mut self.nav.git.view {
            for section in &mut view.sections {
                section.stale = true;
            }
        }
    }

    pub(in crate::ui) fn reload_git(&mut self, cx: &mut Context<Self>) {
        if self.nav.shows(Panel::Git) {
            self.load_changes(cx);
        }
    }

    /// Reads the changes again only when Git answers something else than what is listed.
    pub(in crate::ui) fn poll_git_changes(&mut self, cx: &mut Context<Self>) {
        let git = &self.nav.git;
        // Nothing to compare with yet, or a write of ours is moving the repository.
        // A slow read is waited for rather than joined by another.
        if !self.nav.shows(Panel::Git) || git.writing || git.polling || git.read.is_none() {
            return;
        }
        let Some(root) = self.root.clone() else {
            return;
        };
        let (ws, epoch) = (self.workspace, git.epoch);
        let service = self.services.git.clone();
        self.nav.git.polling = true;
        let job = cx
            .background_executor()
            .spawn(async move { service.status(&root) });
        cx.spawn(async move |this, cx| {
            let status = job.await;
            this.update(cx, |v, cx| {
                v.nav.git.polling = false;
                let git = &v.nav.git;
                // A newer read or a write owns the panel.
                if v.workspace != ws || git.epoch != epoch || git.writing {
                    return;
                }
                let listed = matches!(git.read, Some(Ok(())));
                if status.is_ok_and(|status| !listed || status != git.status) {
                    v.load_changes(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    pub(in crate::ui) fn load_changes(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let ws = self.workspace;
        self.nav.git.epoch += 1;
        let epoch = self.nav.git.epoch;
        if self.git_tab() == settings::GitTab::History {
            self.load_history(false, cx);
        }
        let service = self.services.git.clone();
        let job = cx
            .background_executor()
            .spawn(async move { service.status(&root) });
        cx.spawn(async move |this, cx| {
            let status = job.await;
            this.update(cx, |v, cx| {
                if v.workspace != ws {
                    v.nav.git.writing = false;
                    return;
                }
                if v.nav.git.epoch != epoch {
                    return;
                }
                let git = &mut v.nav.git;
                git.writing = false;
                git.missing = status
                    .as_ref()
                    .is_err_and(|e| e.kind() == io::ErrorKind::Unsupported);
                let paths = |status: &Status| {
                    let entries = status.entries.iter();
                    entries.map(|e| e.path.display().to_string()).collect()
                };
                let before = paths(&git.status);
                let now = status.as_ref().ok().map(paths);
                match status {
                    Ok(status) => {
                        git.status = status;
                        git.read = Some(Ok(()));
                    }
                    Err(e) => {
                        git.status = Status::default();
                        git.read = Some(Err(git_error(&e)));
                    }
                }
                if let Some(root) = v.root.clone() {
                    if let Some(now) = &now {
                        v.close_settled_box(&root, &before, now, cx);
                    }
                    v.load_notes(&root, cx);
                    v.follow_notes(&root, cx);
                }
                v.publish_pending(cx);
                v.follow_status(cx);
                v.follow_pull_form(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// After a read: one section per change, in the order of the list. What was read stays
    /// on screen until it is read again, and a modified draft keeps its section.
    fn follow_status(&mut self, cx: &mut Context<Self>) {
        let asked = std::mem::take(&mut self.nav.git.open_next);
        let shows_commit = self.nav.git.view.as_ref().map(|v| v.commit.is_some());
        // A commit does not change with the working tree.
        if shows_commit == Some(true) || (!asked && shows_commit.is_none()) {
            return;
        }
        let draft = self.editor.as_ref().map(|d| d.path.clone());
        let dirty = self.draft_modified(cx);
        let root = self.root.clone().unwrap_or_default();
        let entries = self.nav.git.status.entries.clone();
        let opening = self.nav.git.view.is_none();
        if opening {
            // Only a comparison that covers the code takes the keyboard from the editor.
            self.refocus = true;
            self.nav.git.views += 1;
        }
        let id = self.nav.git.views;
        let split = self.nav.git.one_column != Some(true);
        let view = self
            .nav
            .git
            .view
            .get_or_insert_with(|| GitView::new(split, id));
        view.anchored(|view| {
            let mut before: Vec<Section> = std::mem::take(&mut view.sections);
            for entry in &entries {
                let found = before
                    .iter()
                    .position(|s| key(&s.entry) == key(entry))
                    .map(|at| before.remove(at));
                view.sections.push(Section {
                    body: found.map_or(Body::Pending, |s| s.body),
                    entry: entry.clone(),
                    stale: true,
                    ticket: 0,
                });
            }
            let kept = before.into_iter().find(|s| {
                view.editing.as_ref() == Some(&key(&s.entry))
                    && dirty
                    && draft.as_deref() == Some(root.join(&s.entry.path).as_path())
            });
            if let Some(section) = kept {
                view.sections.insert(0, section);
            }
        });
        if view
            .editing
            .as_ref()
            .is_some_and(|k| view.position(k).is_none())
        {
            view.editing = None;
        }
        if view.sections.is_empty() {
            self.drop_git_view(cx);
            return;
        }
        // A modified draft that is listed stays the file being edited.
        if view.editing.is_none() && dirty {
            view.editing = view
                .sections
                .iter()
                .find(|s| {
                    working(&s.entry)
                        && draft.as_deref() == Some(root.join(&s.entry.path).as_path())
                })
                .map(|s| key(&s.entry));
        }
        let selected = self.nav.git.selected.as_ref();
        let exact = selected.and_then(|k| view.position(k));
        let target = exact.unwrap_or_else(|| {
            selected
                .and_then(|(_, path)| view.sections.iter().position(|s| s.entry.path == *path))
                .unwrap_or(0)
        });
        if asked || opening || exact.is_none() {
            self.git_show(target, cx);
            self.git_activate(target, false, cx);
        }
        self.git_load_near(cx);
    }

    /// Scrolls to section `at` and marks it.
    pub(super) fn git_show(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(view) = &self.nav.git.view else {
            return;
        };
        view.set_offset(view.top(at));
        self.nav.git.selected = view.sections.get(at).map(|s| key(&s.entry));
        self.nav.git.reveal.set(true);
        cx.notify();
    }

    /// Shows the place asked for, once its file is read.
    pub(super) fn git_goto(&mut self, cx: &mut Context<Self>) {
        let Some(view) = &self.nav.git.view else {
            return;
        };
        let (Some(goto), Some(root)) = (view.goto.clone(), self.root.clone()) else {
            return;
        };
        let line = goto.line;
        // The file of that very name first.
        let exact = view.sections.iter().position(|s| s.entry.path == goto.file);
        let found = exact.or_else(|| {
            view.sections.iter().position(|s| {
                let old = s.entry.old_path.as_ref();
                goto.is(&root, &s.entry.path) || old.is_some_and(|old| goto.is(&root, old))
            })
        });
        let Some(at) = found else {
            if let Some(view) = &mut self.nav.git.view {
                view.goto = None;
            }
            let text = tr(
                "Ese archivo no está en esta comparación",
                "That file is not in this comparison",
            );
            return self.fail(text.into(), cx);
        };
        self.git_show(at, cx);
        if matches!(
            self.nav.git.view.as_ref().map(|v| &v.sections[at].body),
            Some(Body::Pending)
        ) {
            return self.git_load_near(cx);
        }
        let Some(view) = &mut self.nav.git.view else {
            return;
        };
        view.goto = None;
        let Some((line, old_side)) = line else {
            let text = tr(
                "Esa línea no es de esta versión: se muestra el archivo desde arriba",
                "That line is not of this version: the file is shown from its top",
            );
            return self.announce(text.into(), false, cx);
        };
        let (split, wrap) = (view.split, view.wrap);
        let mut row = None;
        view.anchored(|view| {
            let Body::Text(text) = &mut view.sections[at].body else {
                return;
            };
            let find = |text: &Text| {
                (0..text.aligned.shown.len()).find(|&visual| {
                    let (old, new) = text.aligned.numbers(visual);
                    (if old_side { old } else { new }) == Some(line)
                })
            };
            row = find(text);
            // A line of the new file may be in a fold.
            if row.is_none()
                && !old_side
                && let Some(first) = text.aligned.fold_at(text.aligned.row_of(line - 1))
            {
                text.expanded.insert(first);
                text.lay(split, wrap);
                row = find(text);
            }
        });
        if let Some(row) = row
            && let Body::Text(text) = &view.sections[at].body
        {
            let above = text.first_screen(row.saturating_sub(CONTEXT)) as f32 * zf(row_height());
            view.set_offset(view.top(at) + above);
            self.git_scrolled(cx);
        }
        cx.notify();
    }

    /// A press on a row of the list.
    pub(super) fn open_change(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(view) = &mut self.nav.git.view {
            view.pressed = None;
        }
        let Some(wanted) = self.nav.git.status.entries.get(index).map(key) else {
            return;
        };
        self.list_window(WindowRef::Diff(wanted.clone()), cx);
        if self.nav.git.view.is_none() {
            self.nav.git.selected = Some(wanted);
            self.open_git(cx);
            return;
        }
        let Some(at) = self.nav.git.view.as_ref().and_then(|v| v.position(&wanted)) else {
            return;
        };
        self.git_show(at, cx);
        self.git_activate(at, true, cx);
        self.git_load_near(cx);
    }

    /// Brings back the comparison of a diff window. One whose change is gone is dropped.
    pub(in crate::ui) fn show_change(&mut self, wanted: Key, cx: &mut Context<Self>) {
        let entries = &self.nav.git.status.entries;
        let Some(index) = entries
            .iter()
            .position(|e| key(e) == wanted)
            .or_else(|| entries.iter().position(|e| e.path == wanted.1))
        else {
            self.drop_file(&WindowRef::Diff(wanted), cx);
            return;
        };
        self.nav.settings = false;
        self.nav.panel = Some(Panel::Git);
        if self.git_tab() != settings::GitTab::Changes {
            self.show_git_tab(settings::GitTab::Changes, cx);
        }
        let commit = self.nav.git.view.as_ref().map(|v| v.commit.is_some());
        if commit == Some(true) {
            self.drop_git_view(cx);
        }
        let found = key(&self.nav.git.status.entries[index]);
        if found != wanted {
            // The change moved, as from unstaged to staged: its window follows it.
            self.windows_renamed(WindowRef::Diff(wanted), WindowRef::Diff(found.clone()));
        }
        self.nav.git.selected = Some(found);
        if commit == Some(false) {
            self.open_change(index, cx);
            self.reload_git(cx);
        } else {
            self.open_git(cx);
        }
        cx.notify();
    }

    /// The change the list marks.
    pub(in crate::ui) fn git_selected(&self) -> Option<Key> {
        self.nav.git.selected.clone()
    }

    /// The draft the comparison was editing is gone.
    pub(in crate::ui) fn git_forget_draft(&mut self) {
        if let Some(view) = &mut self.nav.git.view {
            view.editing = None;
            view.opening = None;
            for section in &mut view.sections {
                section.stale = true;
            }
        }
    }

    /// After any scroll: the list marks the file in view and its neighbours are read.
    pub(in crate::ui) fn git_scrolled(&mut self, cx: &mut Context<Self>) {
        let Some(view) = &self.nav.git.view else {
            return;
        };
        let seen = view.in_view().map(|s| key(&s.entry));
        if seen.is_some() && seen != self.nav.git.selected {
            self.nav.git.selected = seen;
            self.nav.git.reveal.set(true);
            cx.notify();
        }
        self.git_load_near(cx);
    }

    /// Makes the working file of section `at` the one being edited. `asked` by a press: a
    /// modified draft of another file is then offered to be discarded, never dropped.
    pub(super) fn git_activate(&mut self, at: usize, asked: bool, cx: &mut Context<Self>) {
        let dirty = self.draft_modified(cx);
        let draft = self.editor.as_ref().map(|d| d.path.clone());
        let Some(section) = self.nav.git.view.as_ref().and_then(|v| v.sections.get(at)) else {
            return;
        };
        if !working(&section.entry) || matches!(section.body, Body::Patch(..)) {
            return;
        }
        let wanted = key(&section.entry);
        let full = self.full_path(&section.entry.path);
        let Some(view) = &mut self.nav.git.view else {
            return;
        };
        if dirty && draft != full && !view.replace {
            if asked {
                self.ask(Pending::Compare(wanted), cx);
            }
            return;
        }
        let changed = view.editing.as_ref() != Some(&wanted);
        if changed {
            // The section left shows the file as it is on disk again.
            if let Some(left) = view.editing.as_ref().and_then(|k| view.position(k)) {
                view.sections[left].stale = true;
            }
            view.editing = Some(wanted);
        }
        let already = draft == full;
        self.git_ensure_draft(cx);
        if already && changed {
            self.recheck_disk(cx);
        }
    }

    /// The discard was accepted: the draft goes and the pressed change is edited.
    pub(in crate::ui) fn git_replace_draft(&mut self, wanted: Key, cx: &mut Context<Self>) {
        let Some(view) = &mut self.nav.git.view else {
            return;
        };
        let Some(at) = view.position(&wanted) else {
            return;
        };
        view.replace = true;
        self.git_activate(at, true, cx);
    }

    /// Opens the document of the file being edited, once it is known to be a text.
    fn git_ensure_draft(&mut self, cx: &mut Context<Self>) {
        let dirty = self.draft_modified(cx);
        let draft = self.editor.as_ref().map(|d| d.path.clone());
        let Some(view) = &self.nav.git.view else {
            return;
        };
        let Some(at) = view.editing.as_ref().and_then(|k| view.position(k)) else {
            return;
        };
        let section = &view.sections[at];
        let relative = section.entry.path.clone();
        let Some(full) = self.full_path(&relative) else {
            return;
        };
        if !matches!(section.body, Body::Text(_)) {
            // It turned out not to be a text: the accepted discard is not for another file.
            if matches!(section.body, Body::Patch(..))
                && let Some(view) = &mut self.nav.git.view
            {
                view.replace = false;
            }
            return;
        }
        let replace = view.replace;
        if draft.as_ref() == Some(&full) {
            if let Some(view) = &mut self.nav.git.view {
                view.opening = None;
                view.replace = false;
            }
            self.git_cursor_to_press(cx);
            self.git_text_changed(cx);
            return;
        }
        if view.opening.as_ref() == Some(&full) || (dirty && !replace) {
            return;
        }
        if let Some(view) = &mut self.nav.git.view {
            view.opening = Some(full.clone());
            view.replace = false;
        }
        // The accepted discard is of the draft being left, not one to keep in its window.
        self.windows.replacing = replace;
        match self.nav.targets.get(&relative) {
            Some(&index) => self.open_at(index, None, cx),
            None => self.open_document(None, full, None, cx),
        }
    }

    /// A document was opened, by the comparison or by anything else.
    pub(in crate::ui) fn git_draft_opened(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.editor.as_ref().map(|d| d.path.clone()) else {
            return;
        };
        let root = self.root.clone().unwrap_or_default();
        let Some(view) = &mut self.nav.git.view else {
            return;
        };
        let edited = view.editing.as_ref().map(|(_, p)| root.join(p));
        if edited.as_ref() != Some(&path) {
            if view.opening.is_none() {
                view.editing = None;
            }
            return;
        }
        view.opening = None;
        self.git_cursor_to_press(cx);
        self.git_text_changed(cx);
    }

    /// The draft takes the cursor and the keyboard where its read-only side was pressed.
    fn git_cursor_to_press(&mut self, cx: &mut Context<Self>) {
        let Some(view) = &mut self.nav.git.view else {
            return;
        };
        let edited = view.editing.as_ref();
        if let Some((_, line)) = view.pressed.take_if(|(k, _)| edited == Some(k)) {
            view.focus_draft = true;
            if let Some(draft) = &self.editor {
                draft.editor.update(cx, |e, cx| e.cursor_to(line, cx));
            }
        }
    }

    pub(in crate::ui) fn git_open_failed(&mut self, path: &Path) {
        let Some(view) = &mut self.nav.git.view else {
            return;
        };
        if view.opening.as_deref() == Some(path) {
            view.opening = None;
            view.editing = None;
        }
    }

    /// The draft no longer reads as the rows of its section: keeps them usable at once and
    /// compares again after a pause.
    pub(in crate::ui) fn git_text_changed(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.drafted_section() else {
            return;
        };
        let Some(draft) = &self.editor else {
            return;
        };
        let now = draft.editor.read(cx).text().to_owned();
        let Some(view) = &mut self.nav.git.view else {
            return;
        };
        let (split, wrap) = (view.split, view.wrap);
        let Body::Text(text) = &view.sections[at].body else {
            return;
        };
        if text.new == now {
            return;
        }
        view.anchored(|view| {
            if let Body::Text(text) = &mut view.sections[at].body {
                text.rows = follow(&text.rows, &text.new, &now);
                text.new = now;
                text.lay(split, wrap);
            }
        });
        self.git_compare(cx);
    }

    /// Compares the draft again, off the UI thread; only the newest request lands.
    fn git_compare(&mut self, cx: &mut Context<Self>) {
        let Some(view) = &mut self.nav.git.view else {
            return;
        };
        view.compare += 1;
        let (id, ticket) = (view.id, view.compare);
        let Some(at) = view.editing.as_ref().and_then(|k| view.position(k)) else {
            return;
        };
        let wanted = key(&view.sections[at].entry);
        let Body::Text(text) = &view.sections[at].body else {
            return;
        };
        let (old, new) = (text.old.clone(), text.new.clone());
        let ws = self.workspace;
        let timer = cx.background_executor().timer(COMPARE_DEBOUNCE);
        cx.spawn(async move |this, cx| {
            timer.await;
            let current = |v: &ReviewView| {
                v.workspace == ws
                    && v.nav
                        .git
                        .view
                        .as_ref()
                        .is_some_and(|view| view.id == id && view.compare == ticket)
            };
            if this.read_with(cx, |v, _| current(v)).ok() != Some(true) {
                return;
            }
            let (rows, new) = cx
                .background_executor()
                .spawn(async move {
                    let rows = align(&old, &new);
                    (rows, new)
                })
                .await;
            this.update(cx, |v, cx| {
                if !current(v) {
                    return;
                }
                let Some(view) = &mut v.nav.git.view else {
                    return;
                };
                let (split, wrap) = (view.split, view.wrap);
                view.anchored(|view| {
                    let at = view.position(&wanted);
                    if let Some(Body::Text(text)) = at.map(|at| &mut view.sections[at].body)
                        && text.new == new
                    {
                        text.rows = rows;
                        text.lay(split, wrap);
                    }
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Reads the sections in and around the viewport that have not been read.
    pub(super) fn git_load_near(&mut self, cx: &mut Context<Self>) {
        let Some(view) = &self.nav.git.view else {
            return;
        };
        let near = view.near(view.viewport());
        let wanted: Vec<usize> = (0..view.sections.len())
            .filter(|&at| {
                let section = &view.sections[at];
                section.stale && (near[at] || view.editing.as_ref() == Some(&key(&section.entry)))
            })
            .collect();
        for at in wanted {
            self.git_load(at, cx);
        }
    }

    fn git_load(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let Some(view) = &mut self.nav.git.view else {
            return;
        };
        view.tickets += 1;
        let (id, ticket) = (view.id, view.tickets);
        let section = &mut view.sections[at];
        section.stale = false;
        section.ticket = ticket;
        let entry = section.entry.clone();
        let wanted = key(&entry);
        let ws = self.workspace;
        let git = self.services.git.clone();
        let files = self.services.navigation.clone();
        let highlight = self.services.highlight.clone();
        let compared = view.commit.as_ref().map(history::Opened::compared);
        let job = cx.background_executor().spawn(async move {
            let sides = match &compared {
                Some(compared) => git.commit_sides(&root, compared, &entry)?,
                None => git.sides(&root, &entry)?,
            };
            let Some(sides) = sides else {
                let patch = match &compared {
                    Some(compared) => git.commit_patch(&root, compared, &entry),
                    None => git.patch(&root, &entry),
                };
                return patch.map(|p| {
                    let lines = patch_view(&p);
                    let covered = touches_env(&entry).then(|| covered_patch(&lines));
                    Read::Patch(lines, covered)
                });
            };
            let new = match &sides.new {
                Some(new) => new.clone(),
                None => files.read(&root, &entry.path)?,
            };
            let rows = align(&sides.old, &new);
            let name = language_name(&entry.path);
            let color = |text: &str| fit(text, highlight(name, text));
            io::Result::Ok(Read::Text {
                old_spans: color(&sides.old),
                new_spans: color(&new),
                sides: Box::new(sides),
                new,
                rows,
            })
        });
        cx.spawn(async move |this, cx| {
            let read = job.await;
            this.update(cx, |v, cx| {
                let current = v.workspace == ws
                    && v.nav.git.view.as_ref().is_some_and(|view| {
                        view.id == id
                            && view
                                .position(&wanted)
                                .is_some_and(|at| view.sections[at].ticket == ticket)
                    });
                if current {
                    v.git_loaded(wanted, read, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn git_loaded(&mut self, wanted: Key, read: io::Result<Read>, cx: &mut Context<Self>) {
        let body = match read {
            Ok(Read::Text {
                sides,
                new,
                rows,
                old_spans,
                new_spans,
            }) => {
                let side = Side {
                    lines: sides
                        .old
                        .split('\n')
                        .map(|l| SharedString::new(l.strip_suffix('\r').unwrap_or(l)))
                        .collect(),
                    styles: old_spans.iter().map(line_highlights).collect(),
                };
                let colors = Colors::new(new.clone(), &new_spans);
                let text = new.clone();
                let editor = cx.new(|cx| {
                    let mut editor = Editor::read_only(text, cx);
                    editor.set_colors(colors, cx);
                    editor
                });
                cx.subscribe(&editor, |v, _, e: &FoldClicked, cx| v.git_unfold(e.0, cx))
                    .detach();
                cx.subscribe(&editor, |v, editor, e: &Pressed, cx| {
                    v.git_pressed(editor.entity_id(), e.0, cx)
                })
                .detach();
                Body::Text(Box::new(Text {
                    old: Arc::new(sides.old),
                    side: Rc::new(side),
                    modes: sides.modes,
                    editor,
                    rows,
                    mode_rows: Vec::new(),
                    new,
                    expanded: BTreeSet::new(),
                    aligned: Rc::new(Aligned::new(&[], Vec::new(), true, Rc::default())),
                    columns: 0,
                    screen: None,
                    cursor: 0,
                }))
            }
            Ok(Read::Patch(lines, covered)) => Body::Patch(Rc::new(lines), covered.map(Rc::new)),
            Err(e) => Body::Patch(
                Rc::new(vec![PatchLine {
                    kind: PatchKind::Header,
                    old: None,
                    new: None,
                    text: localize!("No se pudo abrir: {e}", "Could not open: {e}"),
                }]),
                None,
            ),
        };
        // An editor already holding the new text is kept, and with it its cursor.
        let kept = self.nav.git.view.as_ref().and_then(|view| {
            let Body::Text(before) = &view.sections[view.position(&wanted)?].body else {
                return None;
            };
            let Body::Text(text) = &body else {
                return None;
            };
            (before.editor.read(cx).text() == text.new).then(|| before.editor.clone())
        });
        let drafted = self
            .drafted_section()
            .zip(self.nav.git.view.as_ref())
            .is_some_and(|(at, view)| key(&view.sections[at].entry) == wanted);
        let Some(view) = &mut self.nav.git.view else {
            return;
        };
        let (split, wrap) = (view.split, view.wrap);
        view.anchored(|view| {
            let Some(at) = view.position(&wanted) else {
                return;
            };
            let section = &mut view.sections[at];
            let mut body = body;
            if let Body::Text(text) = &mut body {
                if let Body::Text(before) = &mut section.body {
                    text.expanded = std::mem::take(&mut before.expanded);
                    text.cursor = before.cursor;
                }
                if let Some(editor) = kept {
                    text.editor = editor;
                }
                text.lay(split, wrap);
            }
            section.body = body;
        });
        self.git_ensure_draft(cx);
        if drafted {
            self.recheck_disk(cx);
        }
        cx.notify();
        self.git_goto(cx);
    }

    fn git_section_of(&self, editor: gpui::EntityId) -> Option<usize> {
        let view = self.nav.git.view.as_ref()?;
        view.sections.iter().position(|s| match &s.body {
            Body::Text(text) => text.editor.entity_id() == editor,
            _ => false,
        })
    }

    /// A press on a side that cannot be edited: a working file becomes the edited one.
    fn git_pressed(&mut self, editor: gpui::EntityId, line: usize, cx: &mut Context<Self>) {
        let Some(at) = self.git_section_of(editor) else {
            return;
        };
        if let Some(view) = &mut self.nav.git.view {
            let entry = &view.sections[at].entry;
            view.pressed = working(entry).then(|| (key(entry), line));
        }
        self.git_activate(at, true, cx);
    }

    /// Opens the fold hiding `line` in every section that has one there.
    pub(in crate::ui) fn git_unfold(&mut self, line: usize, cx: &mut Context<Self>) {
        let Some(view) = &mut self.nav.git.view else {
            return;
        };
        let (split, wrap) = (view.split, view.wrap);
        let near = view.near(0.);
        view.anchored(|view| {
            for (at, section) in view.sections.iter_mut().enumerate() {
                if let Body::Text(text) = &mut section.body
                    && near[at]
                {
                    let folded = (0..text.aligned.shown.len())
                        .any(|visual| text.aligned.fold_at(visual) == Some(line));
                    if folded {
                        text.expanded.insert(line);
                        text.lay(split, wrap);
                    }
                }
            }
        });
        cx.notify();
    }

    /// Scrolls to the next or the previous block of changes, across files.
    fn git_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(view) = &self.nav.git.view else {
            return;
        };
        let mut stops = Vec::new();
        for (at, section) in view.sections.iter().enumerate() {
            let top = view.top(at);
            let Body::Text(text) = &section.body else {
                stops.push(top);
                continue;
            };
            let changed = |visual| text.aligned.row(visual).is_some_and(|r| r.changed);
            let blocks = (0..text.aligned.shown.len())
                .filter(|&v| changed(v) && (v == 0 || !changed(v - 1)))
                // The header and a little context stay above the block.
                .map(|v| {
                    top + text.first_screen(v.saturating_sub(CONTEXT)) as f32 * zf(row_height())
                });
            let before = stops.len();
            stops.extend(blocks);
            if stops.len() == before {
                stops.push(top);
            }
        }
        let now = view.offset();
        let next = if forward {
            stops.into_iter().find(|&y| y > now + 1.)
        } else {
            stops.into_iter().rev().find(|&y| y < now - 1.)
        };
        if let Some(y) = next {
            view.set_offset(y);
            self.git_scrolled(cx);
            cx.notify();
        }
    }

    /// «Abrir archivo» of section `at`: the normal editor at the change on screen.
    pub(super) fn git_open_file(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(view) = &self.nav.git.view else {
            return;
        };
        let Some(section) = view.sections.get(at) else {
            return;
        };
        let path = section.entry.path.clone();
        // Rows start below the header of the section.
        let visual =
            ((view.offset() - view.top(at) - zf(HEADER)) / zf(row_height())).max(0.) as usize;
        let line = match &section.body {
            Body::Pending => None,
            Body::Patch(lines, _) => lines.iter().skip(visual).chain(lines.iter()).find_map(|l| {
                matches!(l.kind, PatchKind::Added | PatchKind::Removed)
                    .then_some(l.new)
                    .flatten()
                    .map(|n| n - 1)
            }),
            Body::Text(text) => {
                let at = text.row_at(text.visual_at(visual));
                Some(change_line(&text.mode_rows, at))
            }
        };
        // The new side of a staged change or of a commit is stored text: find that line in
        // the working file.
        let stored = matches!(section.entry.group, Group::Staged | Group::Committed);
        let index = match &section.body {
            Body::Text(text) if stored => Some(text.new.clone()),
            _ => None,
        };
        let (Some(index), Some(root), Some(line)) = (index, self.root.clone(), line) else {
            self.browse(path, line.map(|l| l + 1), cx);
            return;
        };
        let full = root.join(&path);
        let draft = self
            .editor
            .as_ref()
            .filter(|d| d.path == full)
            .map(|d| d.editor.read(cx).text().to_owned());
        let files = self.services.navigation.clone();
        let (ws, id, relative) = (self.workspace, view.id, path.clone());
        let job = cx.background_executor().spawn(async move {
            let now = match draft {
                Some(draft) => Some(draft),
                None => files.read(&root, &relative).ok(),
            };
            now.map_or(line, |now| line_in(&align(&index, &now), line))
        });
        cx.spawn(async move |this, cx| {
            let line = job.await;
            this.update(cx, |v, cx| {
                let open = v.nav.git.view.as_ref().is_some_and(|view| view.id == id);
                if v.workspace == ws && open {
                    v.browse(path, Some(line + 1), cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// The old text of a deleted file, to read.
    fn git_previous_version(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let Some(section) = self.nav.git.view.as_ref().and_then(|v| v.sections.get(at)) else {
            return;
        };
        let Body::Text(text) = &section.body else {
            return;
        };
        let lines = text.side.lines.clone();
        let covered = is_dotenv(&section.entry.path).then(|| covered_lines(&lines));
        self.nav.preview_epoch += 1;
        self.nav.preview = Some(Preview {
            root,
            patch: false,
            path: section.entry.path.clone(),
            deleted: true,
            list: ListState::new(lines.len(), ListAlignment::Top, zpx(100.)),
            lines,
            covered,
        });
        self.refocus = true;
        cx.notify();
    }

    /// Takes the comparison off, leaving the editor as a normal one again.
    pub(in crate::ui) fn drop_git_view(&mut self, cx: &mut Context<Self>) {
        // A commit still on its way must not cover what is asked for now.
        self.nav.git.history.cancel_opening();
        self.surface_behind();
        self.env_shown &= self.nav.git.view.is_none();
        if self.nav.git.view.take().is_some()
            && let Some(draft) = &self.editor
        {
            draft.editor.update(cx, |e, _| e.set_diff(None));
        }
    }

    pub(in crate::ui) fn close_git_view(&mut self, cx: &mut Context<Self>) {
        self.drop_git_view(cx);
        // The draft left on screen has its window like any file.
        if let Some(path) = self.editor.as_ref().map(|d| d.path.clone()) {
            self.list_window(WindowRef::File(path), cx);
        }
        self.refocus = true;
        cx.notify();
    }

    /// The branch, where it is sent and how many commits are waiting.
    fn branch_line(&self, branch: String) -> Div {
        let upstream = self.nav.git.status.upstream.as_ref();
        let target = upstream.map(|u| match u.branch == branch {
            true => format!("→ {}", u.remote),
            false => format!("→ {}/{}", u.remote, u.branch),
        });
        let ahead = upstream.and_then(|u| u.ahead).filter(|n| *n > 0);
        row()
            .flex_none()
            .px(zpx(12.))
            .pb(zpx(6.))
            .gap(zpx(8.))
            .child(icon(Icon::Git, ink::muted()))
            .child(div().truncate().font_family(self.mono).child(branch))
            .when_some(target, |el, target| {
                el.child(
                    div()
                        .truncate()
                        .text_size(zpx(12.))
                        .text_color(rgb(ink::muted()))
                        .child(target),
                )
            })
            .child(div().flex_1())
            .when_some(ahead, |el, n| {
                el.child(
                    div()
                        .flex_none()
                        .text_size(zpx(12.))
                        .text_color(rgb(ink::amber()))
                        .child(format!("↑{n}")),
                )
            })
    }

    pub(super) fn changes(&self, cx: &mut Context<Self>) -> Div {
        let git = &self.nav.git;
        let filter = self.nav.query(Field::Changes, cx).trim().to_lowercase();
        let message = match &git.read {
            _ if git.missing => Some(git_missing_text().to_string()),
            None => Some(tr("Consultando Git…", "Checking Git…").to_string()),
            Some(Err(e)) => Some(localize!(
                "No se pudo leer Git: {e}",
                "Could not read Git: {e}"
            )),
            Some(Ok(())) if git.status.entries.is_empty() => {
                Some(tr("Sin cambios pendientes", "Working tree clean").to_string())
            }
            Some(Ok(())) => None,
        };
        let branch = matches!(git.read, Some(Ok(()))).then(|| {
            git.status
                .branch
                .clone()
                .unwrap_or_else(|| tr("HEAD separado", "Detached HEAD").into())
        });
        let matching = |e: &Entry| title(e).to_lowercase().contains(&filter);
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut group = None;
        for (i, entry) in git.status.entries.iter().enumerate() {
            if !matching(entry) {
                continue;
            }
            if group != Some(entry.group) {
                group = Some(entry.group);
                // The whole group, also what the filter hides.
                let total = git
                    .status
                    .entries
                    .iter()
                    .filter(|e| e.group == entry.group)
                    .count();
                rows.push(
                    row()
                        .flex_none()
                        .px(zpx(12.))
                        .pt(zpx(8.))
                        .pb(zpx(3.))
                        .gap(zpx(6.))
                        .text_size(zpx(12.))
                        .text_color(rgb(ink::muted()))
                        .child(group_label(entry.group))
                        .child(total.to_string())
                        .child(div().flex_1())
                        .children(self.stage_all(entry.group, cx))
                        .into_any_element(),
                );
            }
            let open = git.view.is_some()
                && git.selected.as_ref() == Some(&(entry.group, entry.path.clone()));
            if open && git.reveal.take() {
                git.list.scroll_to_item(rows.len());
            }
            rows.push(
                row()
                    .id(("diff", i))
                    .flex_none()
                    .overflow_hidden()
                    .px(zpx(12.))
                    .py(zpx(4.))
                    .gap(zpx(8.))
                    .cursor_pointer()
                    .when(open, |el| el.bg(rgb(ink::selected())))
                    .hover(|s| s.bg(rgb(ink::selected())))
                    .child(self.stage_box(i, entry, cx))
                    .child(
                        div()
                            .flex_none()
                            .w(zpx(10.))
                            .font_family(self.mono)
                            .text_color(rgb(match entry.status {
                                'A' | '?' => ink::green(),
                                'D' | 'U' => ink::red(),
                                _ => ink::amber(),
                            }))
                            .child(entry.status.to_string()),
                    )
                    .child(file_icon(&entry.path))
                    .child(widgets::path_line(&entry.path).flex_1())
                    .child(counts(entry))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.leave_terminal(cx);
                        v.open_change(i, cx);
                    }))
                    .into_any_element(),
            );
        }
        let tabs = git.read.is_some().then(|| self.git_tabs(cx));
        let other = match self.git_tab() {
            settings::GitTab::Changes => None,
            settings::GitTab::History => Some(self.history_list(cx)),
            settings::GitTab::Pulls => Some(self.pulls_panel(cx)),
        };
        if let Some(other) = other {
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .children(tabs)
                .child(other);
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .children(tabs)
            .when_some(branch, |el, branch| {
                el.child(self.branch_line(branch)).child(
                    row()
                        .flex_none()
                        .px(zpx(10.))
                        .pb(zpx(4.))
                        .child(self.search_box(
                            Field::Changes,
                            tr("Buscar cambios", "Find changes"),
                            cx,
                        )),
                )
            })
            .child(
                div()
                    .id("git-files")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .track_scroll(&git.list)
                    .when_some(message, |el, message| {
                        el.child(
                            div()
                                .px(zpx(12.))
                                .py(zpx(6.))
                                .text_color(rgb(ink::muted()))
                                .child(message),
                        )
                    })
                    .when(git.missing, |el| {
                        el.child(self.init_git_button(self.root.clone(), cx))
                    })
                    .children(rows),
            )
            .children(self.commit_form(cx))
    }

    /// Brings the comparison up to date before it is rendered in `width`.
    pub(in crate::ui) fn git_prepare(
        &mut self,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.git_view_shown() || self.terminals.shown {
            return;
        }
        let split = !self.nav.git.one_column.unwrap_or(width < zf(NARROW));
        let text = window.text_system();
        let size = zpx(theme::text_size(13.));
        let family = theme::family(Face::Text, self.mono);
        let advance = text
            .advance(text.resolve_font(&gpui::font(family)), size, 'm')
            .map_or(f32::from(size) * 0.6, |a| f32::from(a.width));
        if let Some(view) = &mut self.nav.git.view {
            let painted = f32::from(view.scroll.bounds().size.width);
            let room = if painted > 0. { painted } else { width };
            let wrap = settings::wrapped().then_some((room, advance));
            if view.split != split || view.wrap != wrap {
                view.lay_all(split, wrap);
            }
        }
        self.git_follow_cursor(cx);
        self.git_load_near(cx);
        let editing = self.git_edits_draft();
        if let Some(draft) = &self.editor {
            let handle = draft.editor.focus_handle(cx);
            let focus = self
                .nav
                .git
                .view
                .as_mut()
                .is_some_and(|v| std::mem::take(&mut v.focus_draft));
            if focus && editing {
                window.focus(&handle, cx);
            } else if !editing && handle.is_focused(window) {
                // A draft that is not on screen takes no keys.
                window.focus(&self.focus, cx);
            }
        }
    }

    /// Every comparison in one scroll, in place of the code.
    pub(in crate::ui) fn git_diff(&self, cx: &mut Context<Self>) -> Div {
        // Only the code takes the chosen background: the bars above it keep the panel's.
        let panel = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .bg(rgb(ink::page()))
            .text_color(rgb(ink::text()));
        let Some(view) = &self.nav.git.view else {
            return panel;
        };
        let split = view.split;
        let editing = self.git_edits_draft();
        let count = view.sections.len();
        let what = match &view.commit {
            Some(opened) => opened.title(count),
            None => localize!("Cambios · {count} archivos", "Changes · {count} files"),
        };
        let (mode, toggle) = if split {
            (Icon::Split, tr("Dividido", "Split"))
        } else {
            (Icon::Unified, tr("Unificado", "Unified"))
        };
        let toolbar = row()
            .flex_none()
            .h(zpx(36.))
            .px(zpx(14.))
            .gap(zpx(8.))
            .border_b_1()
            .border_color(rgb(ink::line()))
            .child(div().flex_1().truncate().child(what))
            .child(
                tool_button("git-previous", Icon::Up, "", ink::white(), true)
                    .on_click(cx.listener(|v, _, _, cx| v.git_step(false, cx))),
            )
            .child(
                tool_button("git-next", Icon::Down, "", ink::white(), true)
                    .on_click(cx.listener(|v, _, _, cx| v.git_step(true, cx))),
            )
            .child(
                tool_button("git-mode", mode, toggle, ink::white(), true).on_click(cx.listener(
                    move |v, _, _, cx| {
                        v.nav.git.one_column = Some(split);
                        cx.notify();
                    },
                )),
            )
            .child(
                tool_button(
                    "git-close",
                    Icon::Close,
                    tr("Cerrar · Esc", "Close · Esc"),
                    ink::white(),
                    true,
                )
                .on_click(cx.listener(|v, _, _, cx| v.close_git_view(cx))),
            );
        let find = editing && self.find.open;
        let scroll = self.git_sections(cx);
        panel
            .child(toolbar)
            .children(self.commit_bar(cx))
            .when(find, |el| el.child(self.find_bar(cx)))
            .child(scroll)
            .children(
                self.notes_place()
                    .and_then(|place| self.notes_strip(&place, &HashSet::new(), false, cx)),
            )
    }

    /// What the notes of this comparison are kept under.
    fn notes_place(&self) -> Option<Place> {
        let view = self.nav.git.view.as_ref()?;
        let sha = |c: &history::Opened| history::short(&c.commit.sha);
        Some(Place {
            folder: self.root.clone()?,
            source: view.commit.as_ref().map(|c| format!("commit {}", sha(c))),
        })
    }

    /// The lines selected in the new side of section `at`, or in the one with the keyboard,
    /// the name of the file and whether its values are covered, with the whole text of that side.
    /// Without a selection, the line of the cursor.
    pub(in crate::ui) fn git_chosen(
        &self,
        at: Option<usize>,
        window: &Window,
        cx: &App,
    ) -> Option<(Place, (String, bool), Pick, String)> {
        if !self.git_view_shown() {
            return None;
        }
        let sections = &self.nav.git.view.as_ref()?.sections;
        let shown = |at: usize| match &sections[at].body {
            Body::Text(_) if self.git_drafted(at) => Some(&self.editor.as_ref()?.editor),
            Body::Text(text) => Some(&text.editor),
            _ => None,
        };
        let focused = |at: &usize| {
            shown(*at).is_some_and(|editor| editor.focus_handle(cx).is_focused(window))
        };
        let at = at.or_else(|| (0..sections.len()).find(focused))?;
        let editor = shown(at)?.read(cx);
        let (text, chosen) = (editor.text(), editor.selection());
        let line_of = |offset: usize| text[..offset].matches('\n').count();
        let first = line_of(chosen.start);
        let mut last = line_of(chosen.end);
        // Dragged down to where a line begins: that line is not chosen.
        if last > first && text[..chosen.end].ends_with('\n') {
            last -= 1;
        }
        let lines = text.split('\n').skip(first).take(last - first + 1);
        let pick = Pick {
            side: NoteSide::New,
            first: first + 1,
            lines: lines
                .map(|l| l.strip_suffix('\r').unwrap_or(l).to_owned())
                .collect(),
        };
        let entry = &sections[at].entry;
        if entry.status == 'D' {
            return None;
        }
        let file = (entry.path.display().to_string(), touches_env(entry));
        Some((self.notes_place()?, file, pick, text.to_owned()))
    }

    /// Selects `range` in the new side of section `at`.
    #[cfg(all(test, target_os = "linux"))]
    pub(in crate::ui) fn git_select(
        &mut self,
        at: usize,
        range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) {
        let Body::Text(text) = &self.nav.git.view.as_ref().expect("a comparison").sections[at].body
        else {
            panic!("a text comparison");
        };
        let editor = match self.git_drafted(at) {
            true => self.editor.as_ref().expect("a draft").editor.clone(),
            false => text.editor.clone(),
        };
        editor.update(cx, |e, cx| e.select_range(range, cx));
    }

    /// Scrolls the comparison to the file at `path`.
    pub(in crate::ui) fn git_show_path(&mut self, path: &Path, cx: &mut Context<Self>) {
        let view = self.nav.git.view.as_ref();
        if let Some(at) = view.and_then(|v| v.sections.iter().position(|s| s.entry.path == path)) {
            self.git_show(at, cx);
            self.git_load_near(cx);
        }
    }

    /// Opens the fold the cursor of the draft moved into.
    fn git_follow_cursor(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.drafted_section() else {
            return;
        };
        let Some(draft) = self.editor.as_ref().map(|d| d.editor.clone()) else {
            return;
        };
        let line = draft.read(cx).line();
        let Some(view) = &mut self.nav.git.view else {
            return;
        };
        let (split, wrap) = (view.split, view.wrap);
        let Body::Text(text) = &mut view.sections[at].body else {
            return;
        };
        if std::mem::replace(&mut text.cursor, line) == line {
            return;
        }
        let hidden = matches!(
            text.aligned.shown.get(text.aligned.row_of(line)),
            Some(Shown::Fold { .. })
        );
        if hidden {
            text.expanded.insert(line);
            text.lay(split, wrap);
            let (aligned, columns) = (text.aligned.clone(), text.columns);
            let scroll = view.scroll.clone();
            let top = px(view.top(at) + zf(HEADER));
            draft.update(cx, |e, cx| {
                e.set_diff(Some(Placed {
                    aligned,
                    scroll,
                    top,
                    columns,
                }));
                e.show_cursor(cx);
            });
        }
    }

    fn git_sections(&self, cx: &mut Context<Self>) -> Div {
        let Some(view) = &self.nav.git.view else {
            return div();
        };
        let (scroll, viewport) = (view.scroll.clone(), view.viewport());
        let mut children: Vec<AnyElement> = Vec::new();
        for (at, near) in view.near(viewport / 2.).into_iter().enumerate() {
            // A file out of sight is only the room it takes.
            children.push(match near {
                true => self.git_section(at, cx).into_any_element(),
                false => div()
                    .flex_none()
                    .h(px(view.sections[at].height()))
                    .into_any_element(),
            });
        }
        // Room below the last file, so any of them can be scrolled to the top.
        let last = view.sections.last().map_or(0., Section::height);
        self.text_surface(ink::page(), div().flex_1().min_h_0())
            .child(
                div()
                    .id("git-sections")
                    .flex()
                    .flex_col()
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
                    .children(children)
                    .child(div().flex_none().h(px((viewport - last).max(0.)))),
            )
            .child(self.git_width_watch(cx))
            .child(super::super::scrollbar::scrollbar(
                "git-bar",
                super::super::scrollbar::Scrolled::Area(scroll),
            ))
    }

    /// Lines are wrapped to the width painted last: when a resize changes it, one more frame
    /// wraps them to the new one.
    fn git_width_watch(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity();
        gpui::canvas(
            move |_, window, cx| {
                let stale = view.read(cx).nav.git.view.as_ref().is_some_and(|git| {
                    let painted = f32::from(git.scroll.bounds().size.width);
                    git.wrap
                        .is_some_and(|(room, _)| painted > 0. && room != painted)
                });
                if stale {
                    let view = view.clone();
                    window.on_next_frame(move |_, cx| view.update(cx, |_, cx| cx.notify()));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0()
    }

    fn git_section(&self, at: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let section = div()
            .id(("git-section", at))
            .flex()
            .flex_col()
            .flex_none()
            .child(self.git_header(at, cx));
        let drafted = self.git_drafted(at);
        let Some(view) = &self.nav.git.view else {
            return section;
        };
        let body_top = view.top(at) + zf(HEADER);
        let mono = theme::family(Face::Text, self.mono);
        let covered = self.env_section_covered(&view.sections[at].entry);
        match &view.sections[at].body {
            Body::Pending => section.child(
                div()
                    .flex_none()
                    .h(px(view.sections[at].rows() as f32 * zf(row_height())))
                    .px(zpx(14.))
                    .text_color(rgb(theme::legible(
                        ink::muted(),
                        theme::surface(ink::page()),
                    )))
                    .child(tr("Cargando…", "Loading…")),
            ),
            Body::Patch(lines, masked) => {
                let lines = masked.as_ref().filter(|_| covered).unwrap_or(lines);
                // Only the rows near the viewport are built.
                let first = ((view.offset() - body_top) / zf(row_height())).max(0.) as usize;
                let first = first.saturating_sub(4).min(lines.len());
                let shown = (view.viewport() / zf(row_height())) as usize + 8;
                let end = (first + shown).min(lines.len());
                section.child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .font_family(mono)
                        .text_size(zpx(theme::text_size(13.)))
                        .child(div().flex_none().h(px(first as f32 * zf(row_height()))))
                        .children(lines[first..end].iter().map(patch_row))
                        .child(
                            div()
                                .flex_none()
                                .h(px((lines.len() - end) as f32 * zf(row_height()))),
                        ),
                )
            }
            Body::Text(text) => {
                let editor = match &self.editor {
                    Some(draft) if drafted => draft.editor.clone(),
                    _ => text.editor.clone(),
                };
                let placed = Placed {
                    aligned: text.aligned.clone(),
                    scroll: view.scroll.clone(),
                    top: px(body_top),
                    columns: text.columns,
                };
                let section_at = &view.sections[at];
                let height = text.screen_rows() as f32 * zf(row_height()) + section_at.bar();
                let colored = self.colors;
                editor.update(cx, |e, _| {
                    e.set_view(Vec::new(), colored);
                    e.set_covered(covered);
                    e.set_diff(Some(placed));
                });
                section.child(
                    div()
                        .relative()
                        .flex_none()
                        .h(px(height))
                        .overflow_hidden()
                        .font_family(mono)
                        .text_size(zpx(theme::text_size(13.)))
                        .line_height(zpx(row_height()))
                        .child(editor)
                        .children(self.git_block_buttons(at, text, cx)),
                )
            }
        }
    }

    /// The visual row each block of section `at` starts on, for the changes a block can be
    /// moved in or out of: an addition or a deletion is one block, the box of its row.
    pub(super) fn git_blocks(&self, at: usize) -> Vec<usize> {
        let section = self.nav.git.view.as_ref().and_then(|v| v.sections.get(at));
        let Some(section) = section.filter(|s| {
            matches!(
                (s.entry.group, s.entry.status),
                (Group::Unstaged, 'M') | (Group::Staged, 'M' | 'R')
            )
        }) else {
            return Vec::new();
        };
        let Body::Text(text) = &section.body else {
            return Vec::new();
        };
        let changed = |visual| text.aligned.row(visual).is_some_and(|r| r.changed);
        (0..text.aligned.shown.len())
            .filter(|&v| changed(v) && (v == 0 || !changed(v - 1)))
            .collect()
    }

    /// Block `n` of section `at` with the texts it is shown in.
    pub(super) fn git_block(&self, at: usize, n: usize) -> Option<(Entry, Block)> {
        let section = self.nav.git.view.as_ref()?.sections.get(at)?;
        let Body::Text(text) = &section.body else {
            return None;
        };
        self.git_blocks(at).get(n)?;
        let block = Block {
            old: text.old.to_string(),
            new: text.new.clone(),
            run: runs(&text.rows).into_iter().nth(n)?,
        };
        Some((section.entry.clone(), block))
    }

    /// The button of each block of section `at`, at the right of its first row.
    fn git_block_buttons(&self, at: usize, text: &Text, cx: &mut Context<Self>) -> Vec<Div> {
        let Some(view) = &self.nav.git.view else {
            return Vec::new();
        };
        let (drawing, label, color) = match view.sections[at].entry.group {
            Group::Staged => (
                Icon::Minus,
                tr("Quitar bloque", "Unstage block"),
                ink::amber(),
            ),
            _ => (
                Icon::Plus,
                tr("Preparar bloque", "Stage block"),
                ink::green(),
            ),
        };
        let ready = !self.nav.git.writing;
        let blocks = self.git_blocks(at).into_iter().enumerate();
        blocks
            .map(|(n, visual)| {
                div()
                    .absolute()
                    .top(px(text.first_screen(visual) as f32 * zf(row_height())))
                    .right(zpx(16.))
                    .h(zpx(row_height()))
                    .flex()
                    .items_center()
                    // A press on it is not a press on the code below.
                    .occlude()
                    .bg(rgb(ink::panel()))
                    .child(
                        tool_button(("git-block", n), drawing, label, color, ready)
                            .border_color(rgb(color))
                            .on_click(cx.listener(move |v, _, _, cx| v.toggle_block(at, n, cx))),
                    )
            })
            .collect()
    }

    /// The separator of a file: its path, what changed and where, and how to open it.
    pub(super) fn git_header(&self, at: usize, cx: &mut Context<Self>) -> Div {
        let drafted = self.git_drafted(at);
        let modified = drafted && self.draft_modified(cx);
        let Some(view) = &self.nav.git.view else {
            return div();
        };
        let section = &view.sections[at];
        let entry = &section.entry;
        let parent = view.commit.as_ref().map(|c| c.compared().parent.is_some());
        let sides = match entry.group {
            Group::Committed if parent == Some(false) => tr("Vacío → Commit", "Empty → Commit"),
            Group::Committed => tr("Padre → Commit", "Parent → Commit"),
            Group::Staged => tr("Último commit → Índice", "Last commit → Index"),
            Group::Unstaged => tr("Índice → Trabajo", "Index → Working tree"),
            Group::Untracked => tr("Vacío → Trabajo", "Empty → Working tree"),
            Group::Conflict => tr("Conflicto sin resolver", "Unresolved conflict"),
        };
        let mut notes = vec![sides.to_string()];
        let (mut totals, mut first, mut last) = (None, None, None);
        match &section.body {
            Body::Pending => {}
            Body::Patch(lines, _) => {
                let changed = lines
                    .iter()
                    .filter(|l| matches!(l.kind, PatchKind::Added | PatchKind::Removed));
                for line in changed.filter_map(|l| l.new.or(l.old)) {
                    first = first.or(Some(line));
                    last = Some(line);
                }
            }
            Body::Text(text) => {
                totals = Some(row_counts(&text.rows));
                for row in text.rows.iter().filter(|r| r.changed) {
                    let Some(line) = row.new.or(row.old) else {
                        continue;
                    };
                    first = first.or(Some(line + 1));
                    last = Some(line + 1);
                }
                if let Some((before, after)) = &text.modes {
                    notes.push(localize!(
                        "Permisos {before} → {after}",
                        "Mode {before} → {after}"
                    ));
                }
                if text.old.contains("\r\n") != text.new.contains("\r\n")
                    && !text.old.is_empty()
                    && !text.new.is_empty()
                {
                    notes.push(tr("Cambian los finales de línea", "Line endings differ").into());
                }
            }
        }
        if modified {
            // The dot beside its name says it.
        } else if !drafted && working(entry) && matches!(section.body, Body::Text(_)) {
            notes.push(
                tr(
                    "Clic a la derecha para editar",
                    "Click the right side to edit",
                )
                .into(),
            );
        } else if !working(entry) {
            notes.push(tr("Solo lectura", "Read-only").into());
        }
        let location = first.zip(last).map(|(a, b)| {
            if a == b {
                localize!("línea {a}", "line {a}")
            } else {
                localize!("líneas {a}–{b}", "lines {a}–{b}")
            }
        });
        let (added, removed) = totals.map_or_else(
            || entry.lines.unwrap_or_default(),
            |(a, r)| (a as u32, r as u32),
        );
        let counted = Entry {
            lines: Some((added, removed)),
            ..entry.clone()
        };
        let deleted = entry.status == 'D';
        let active = self.nav.git.selected.as_ref() == Some(&key(entry));
        let first_line = row()
            .gap(zpx(10.))
            .child(file_icon(&entry.path))
            .child(div().min_w_0().truncate().child(title(entry)))
            .children(modified.then(unsaved_dot))
            .child(counts(&counted).ml(px(0.)))
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_size(zpx(12.))
                    .text_color(rgb(ink::muted()))
                    .children(location),
            )
            .when(!deleted && matches!(section.body, Body::Text(_)), |el| {
                el.child(
                    tool_button(
                        ("git-note", at),
                        Icon::Plus,
                        tr("Nota", "Note"),
                        ink::white(),
                        true,
                    )
                    .on_click(cx.listener(move |v, _, w, cx| v.start_git_note(at, w, cx))),
                )
            })
            .child(self.file_history_button(at, entry, cx))
            .when(!deleted || matches!(section.body, Body::Text(_)), |el| {
                el.child(if deleted {
                    tool_button(
                        ("git-previous-version", at),
                        Icon::History,
                        tr("Versión anterior", "Previous version"),
                        ink::white(),
                        true,
                    )
                    .on_click(cx.listener(move |v, _, _, cx| v.git_previous_version(at, cx)))
                } else {
                    tool_button(
                        ("git-open", at),
                        Icon::File,
                        tr("Abrir archivo", "Open file"),
                        ink::white(),
                        true,
                    )
                    .on_click(cx.listener(move |v, _, _, cx| v.git_open_file(at, cx)))
                })
            });
        let second_line = row().gap(zpx(10.)).text_size(zpx(12.)).child(
            div()
                .flex_1()
                .truncate()
                .text_color(rgb(ink::muted()))
                .child(notes.join(" · ")),
        );
        div()
            .flex()
            .flex_col()
            .flex_none()
            .justify_center()
            .gap(zpx(3.))
            .h(zpx(HEADER))
            .overflow_hidden()
            .px(zpx(14.))
            .bg(rgb(if active {
                ink::selected()
            } else {
                ink::panel()
            }))
            // Not the text color of the code around it, which is chosen for its background.
            .text_color(rgb(ink::text()))
            .border_t_1()
            .border_color(rgb(ink::line()))
            .child(first_line)
            .child(second_line)
    }
}

/// The patch of a `.env` file with its values covered, line by line.
pub(super) fn covered_patch(lines: &[PatchLine]) -> Vec<PatchLine> {
    let texts: Vec<_> = lines.iter().map(|line| line.text.as_str()).collect();
    let covered = mask_patch(&texts.join("\n"));
    let covered = lines.iter().zip(covered.split('\n'));
    covered
        .map(|(line, text)| PatchLine {
            text: text.to_owned(),
            ..*line
        })
        .collect()
}

/// One line of a patch with its numbers; a changed one is colored from edge to edge.
pub(super) fn patch_row(line: &PatchLine) -> Div {
    let number = |n: Option<usize>| {
        div()
            .flex_none()
            .w(zpx(theme::text_size(48.)))
            .pr(zpx(6.))
            .text_size(zpx(theme::text_size(12.)))
            .text_color(rgb(theme::editor().line_number))
            .flex()
            .justify_end()
            .children(n.map(|n| n.to_string()))
    };
    // Added and removed lines keep the chosen text color over their tint.
    let state = match line.kind {
        PatchKind::Header => Some(ink::muted()),
        PatchKind::Hunk => Some(ink::blue()),
        _ => None,
    };
    row()
        .flex_none()
        .w_full()
        .h(zpx(row_height()))
        .overflow_hidden()
        .whitespace_nowrap()
        .when_some(patch_tint(line.kind), |el, tint| el.bg(rgba(tint)))
        .when_some(state, |el, color| {
            el.text_color(rgb(theme::legible(color, theme::surface(ink::page()))))
        })
        .child(number(line.old))
        .child(number(line.new))
        .child(div().min_w_0().pl(zpx(8.)).child(line.text.clone()))
}

fn patch_tint(kind: PatchKind) -> Option<u32> {
    match kind {
        PatchKind::Added => Some(theme::editor().added),
        PatchKind::Removed => Some(theme::editor().removed),
        _ => None,
    }
}
