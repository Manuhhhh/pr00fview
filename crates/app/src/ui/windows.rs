//! The numbered window bars: one for the open files and one for the terminal's tabs.
use super::{
    Draft, Pending, ReviewView, empty_review,
    navigation::Panel,
    navigation::{Field, Key},
    panes::filename,
    style::*,
    theme::ink,
    tr,
};
use crate::language::localize;
use gpui::{
    AppContext as _, ClipboardItem, Context, Div, InteractiveElement as _, IntoElement, Keystroke,
    MouseButton, ParentElement as _, Pixels, Point, Render, ScrollHandle, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, rgb,
};
use pr00fview_core::domain::keymap::Command;
use pr00fview_core::ports::git::Group;
use std::path::{Path, PathBuf};

use super::keys;
use super::settings::zpx;

/// Narrower than this a window is hard to press: the bar scrolls sideways instead.
pub(super) const MIN_WINDOW: f32 = 150.;

/// The open files, in bar order. The one on screen lives in `ReviewView::editor`; the
/// others wait here with their drafts.
#[derive(Default)]
pub(super) struct Windows {
    pub(super) files: Vec<WindowRef>,
    pub(super) parked: Vec<Draft>,
    /// The draft being left was discarded on purpose: it does not wait in its window.
    pub(super) replacing: bool,
    /// Files opened at start, waiting for their project.
    pub(super) waiting: Vec<PathBuf>,
    /// The last input asked for a window of its own: Shift was held.
    pub(super) beside: bool,
    /// The window last on screen: the next one opened takes its place.
    last: Option<WindowRef>,
    files_scroll: ScrollHandle,
    pub(super) tabs_scroll: ScrollHandle,
    /// Windows that cannot be closed. Kept while the app runs.
    pinned: Vec<WindowRef>,
    /// The right-click menu, where it was opened and on which window.
    menu: Option<(Point<Pixels>, WindowRef)>,
}

/// A window of either bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum WindowRef {
    File(PathBuf),
    /// A file of the Git changes, shown in the comparison. Its path is the repository's.
    Diff(Key),
    Tab(u64),
    /// Settings, open like one more file.
    Settings,
    /// A terminal of the side list, which is no window: it only has the menu.
    Workspace(u64),
}

#[derive(Clone, Copy)]
enum Entry {
    Rename,
    Pin,
    CopyPath,
    Close,
    CloseOthers,
    MoveFirst,
    MoveLast,
}

/// Which bar a chord speaks to: Ctrl the files, Alt the terminal's tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Bar {
    Files,
    Terminals,
}

/// Places are counted from zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Chord {
    /// Show the window at this place.
    Pick(usize),
    /// Show the one `.0` places to the side, going round.
    Step(isize),
    /// Trade places with the window at this place.
    Swap(usize),
    /// Trade places with the one `.0` places to the side, going round.
    Move(isize),
}

/// The place of a digit typed with Shift, which GPUI reports as the symbol on that key.
fn shifted_digit(key: &str, us: bool) -> Option<usize> {
    let symbols = if us { "!@#$%^&*(" } else { "!\"#$%&/()" };
    if !us && key == "·" {
        return Some(2);
    }
    let mut typed = key.chars();
    let symbol = typed.next().filter(|_| typed.next().is_none())?;
    symbols.chars().position(|c| c == symbol)
}

/// The digit from 1 to 9 of a press, and whether Shift goes with it.
pub(super) fn digit(stroke: &Keystroke, us: bool) -> Option<(usize, bool)> {
    match stroke.key.parse::<usize>() {
        Ok(n) => (1..=9).contains(&n).then_some((n, stroke.modifiers.shift)),
        Err(_) => Some((shifted_digit(&stroke.key, us)? + 1, true)),
    }
}

/// `us` is whether the keyboard layout is the US one, which decides the shifted digits.
pub(super) fn window_chord(stroke: &Keystroke, us: bool) -> Option<(Bar, Chord)> {
    use Command::*;
    let (files, tabs) = (Bar::Files, Bar::Terminals);
    let steps = [
        (PreviousFile, files, Chord::Step(-1)),
        (NextFile, files, Chord::Step(1)),
        (MoveFileLeft, files, Chord::Move(-1)),
        (MoveFileRight, files, Chord::Move(1)),
        (PreviousTab, tabs, Chord::Step(-1)),
        (NextTab, tabs, Chord::Step(1)),
        (MoveTabLeft, tabs, Chord::Move(-1)),
        (MoveTabRight, tabs, Chord::Move(1)),
    ];
    let step = steps.iter().find(|(c, ..)| keys::pressed(*c, stroke));
    if let Some(&(_, bar, chord)) = step {
        return Some((bar, chord));
    }
    let (n, shift) = digit(stroke, us)?;
    let held = gpui::Modifiers {
        shift,
        ..stroke.modifiers
    };
    [
        (PickFile, files, Chord::Pick(n - 1)),
        (SwapFile, files, Chord::Swap(n - 1)),
        (PickTab, tabs, Chord::Pick(n - 1)),
        (SwapTab, tabs, Chord::Swap(n - 1)),
    ]
    .into_iter()
    .find(|(command, ..)| keys::runs(*command, &n.to_string(), &held))
    .map(|(_, bar, chord)| (bar, chord))
}

/// The place a chord points at among `count` windows, from the one at `current`.
pub(super) fn target_place(chord: Chord, current: usize, count: usize) -> Option<usize> {
    let place = match chord {
        Chord::Pick(place) | Chord::Swap(place) => place,
        Chord::Step(step) | Chord::Move(step) => {
            (current as isize + step).checked_rem_euclid(count as isize)? as usize
        }
    };
    (place < count).then_some(place)
}

/// The places a dragged window trades with, one neighbour at a time, so the ones in
/// between shift and keep their order, as the tabs of a browser do.
pub(super) fn drag_steps(from: usize, to: usize) -> Vec<usize> {
    if to > from {
        (from + 1..=to).collect()
    } else {
        (to..from).rev().collect()
    }
}

/// A window being dragged, drawn beside the pointer. It is only dropped on its own bar.
#[derive(Clone)]
pub(super) struct Dragged<const BAR: u8> {
    pub(super) window: WindowRef,
    pub(super) name: String,
    /// Where in its box the drag started: the preview is drawn from that box's corner.
    pub(super) grabbed: gpui::Point<gpui::Pixels>,
}

impl<const BAR: u8> Dragged<BAR> {
    /// The preview of a drag started at `grabbed`.
    pub(super) fn preview(&self, grabbed: gpui::Point<gpui::Pixels>) -> Self {
        Self {
            grabbed,
            ..self.clone()
        }
    }
}

pub(super) type DraggedFile = Dragged<0>;
pub(super) type DraggedTab = Dragged<1>;

impl<const BAR: u8> Render for Dragged<BAR> {
    /// The label, centered on the pointer: an empty box under it, which the label
    /// overflows evenly on every side.
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().pl(self.grabbed.x).pt(self.grabbed.y).child(
            div().size_0().flex().items_center().justify_center().child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .px(zpx(10.))
                    .py(zpx(6.))
                    .rounded(zpx(4.))
                    .border_1()
                    .border_color(rgb(ink::line()))
                    .bg(rgb(ink::selected()))
                    .text_color(rgb(ink::white()))
                    .text_size(zpx(12.))
                    .child(self.name.clone()),
            ),
        )
    }
}

impl Windows {
    /// The files belong to the project that is left; the terminals and their pins stay.
    pub(super) fn leave_project(&mut self) {
        let pinned = std::mem::take(&mut self.pinned);
        *self = Self {
            waiting: std::mem::take(&mut self.waiting),
            pinned: pinned
                .into_iter()
                .filter(|w| matches!(w, WindowRef::Tab(_)))
                .collect(),
            ..Self::default()
        };
    }
}

/// The file name, with its folder when another open file is called the same.
fn label(path: &Path, open: &[PathBuf]) -> String {
    let name = filename(&path.display().to_string()).to_owned();
    let twins = open
        .iter()
        .filter(|p| p.file_name() == path.file_name())
        .count();
    match path.parent().and_then(Path::file_name) {
        Some(folder) if twins > 1 => format!("{}/{name}", folder.to_string_lossy()),
        _ => name,
    }
}

/// A terminal tab is this wide, like a browser's: it narrows down to `MIN_WINDOW` only
/// when the bar is full.
pub(super) const TAB_WINDOW: f32 = 240.;

/// A strip of windows, scrolling sideways without a bar when they no longer fit.
pub(super) fn strip(id: &'static str, scroll: &ScrollHandle) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_x_scroll()
        .track_scroll(scroll)
}

/// One window of a strip: its number, then whatever the caller adds.
pub(super) fn window_tab(id: (&'static str, usize), place: usize, active: bool) -> Stateful<Div> {
    row()
        .id(id)
        .h_full()
        .px(zpx(10.))
        .gap(zpx(8.))
        .border_r_1()
        .border_color(rgb(ink::line()))
        .cursor_pointer()
        .when(active, |el| {
            el.bg(rgb(ink::page())).text_color(rgb(ink::white()))
        })
        .when(!active, |el| {
            el.text_color(rgb(ink::muted()))
                .hover(|s| s.bg(rgb(ink::selected())))
        })
        .child(
            div()
                .flex_none()
                .text_size(zpx(11.))
                .text_color(rgb(ink::muted()))
                .child((place + 1).to_string()),
        )
}

impl ReviewView {
    pub(super) fn draft_of(&self, path: &Path) -> Option<&Draft> {
        self.editor
            .iter()
            .chain(&self.windows.parked)
            .find(|d| d.path == path)
    }

    /// The first open file with unsaved changes, the one on screen before the others.
    pub(super) fn unsaved_file(&self, cx: &gpui::App) -> Option<PathBuf> {
        self.editor
            .iter()
            .chain(&self.windows.parked)
            .find(|d| d.editor.read(cx).modified())
            .map(|d| d.path.clone())
    }

    /// The file a window of the files bar is about.
    fn window_path(&self, window: &WindowRef) -> Option<PathBuf> {
        match window {
            WindowRef::File(path) => Some(path.clone()),
            WindowRef::Diff((_, relative)) => self.root.as_ref().map(|r| r.join(relative)),
            WindowRef::Tab(_) | WindowRef::Settings | WindowRef::Workspace(_) => None,
        }
    }

    /// Whether a window other than `except` is about `path`.
    fn listed(&self, path: &Path, except: Option<&WindowRef>) -> bool {
        self.windows
            .files
            .iter()
            .filter(|w| Some(*w) != except)
            .any(|w| self.window_path(w).as_deref() == Some(path))
    }

    /// The window of the files bar that is on screen.
    fn active_window(&self) -> Option<WindowRef> {
        if self.terminals.shown {
            return None;
        }
        if self.settings_shown() {
            return Some(WindowRef::Settings);
        }
        let window = if self.git_view_shown() {
            WindowRef::Diff(self.git_selected()?)
        } else if self.surface_shown() {
            return None;
        } else {
            WindowRef::File(self.editor.as_ref()?.path.clone())
        };
        self.windows.files.contains(&window).then_some(window)
    }

    /// Whether the settings window is the one on screen, terminals aside.
    pub(super) fn settings_shown(&self) -> bool {
        self.nav.settings && self.windows.files.contains(&WindowRef::Settings)
    }

    /// Opens or returns to the settings window. It never takes a file's place, and no file
    /// takes its place: it stays until closed.
    pub(super) fn show_settings_window(&mut self, cx: &mut Context<Self>) {
        let bar = &mut self.windows;
        let found = bar.files.iter().position(|w| *w == WindowRef::Settings);
        let at = found.unwrap_or_else(|| self.add_window(WindowRef::Settings));
        self.windows.files_scroll.scroll_to_item(at);
        self.nav.settings = true;
        self.leave_terminal(cx);
        cx.notify();
    }

    /// Puts `window` in the files bar and brings it into sight. A new one takes the place
    /// of the window last on screen, unless it was asked beside it or that one must stay.
    pub(super) fn list_window(&mut self, window: WindowRef, cx: &gpui::App) {
        let found = self.windows.files.iter().position(|w| *w == window);
        let at = found
            .or_else(|| self.take_place(&window, cx))
            .unwrap_or_else(|| self.add_window(window.clone()));
        self.windows.last = Some(window);
        self.windows.files_scroll.scroll_to_item(at);
    }

    fn add_window(&mut self, window: WindowRef) -> usize {
        self.windows.files.push(window);
        self.windows.files.len() - 1
    }

    /// Hands the window last on screen over to `window`, when nothing would be lost.
    fn take_place(&mut self, window: &WindowRef, cx: &gpui::App) -> Option<usize> {
        if self.windows.beside {
            return None;
        }
        let last = self.windows.last.clone()?;
        let at = self.windows.files.iter().position(|w| *w == last)?;
        // Nor may it be the only way left to an edit, as a staged comparison can be.
        if self.pinned(&last) || self.edited(&last, cx) || self.holds_edit(&last, cx) {
            return None;
        }
        self.windows.files[at] = window.clone();
        if let Some(path) = self.window_path(&last).filter(|p| !self.listed(p, None)) {
            self.windows.parked.retain(|d| d.path != path);
        }
        Some(at)
    }

    /// Whether the file of `window` has changes that were not saved.
    fn edited(&self, window: &WindowRef, cx: &gpui::App) -> bool {
        // What is staged is not the file being edited.
        !matches!(window, WindowRef::Diff((Group::Staged, _)))
            && self
                .window_path(window)
                .and_then(|path| self.draft_of(&path))
                .is_some_and(|d| d.editor.read(cx).modified())
    }

    /// A window for a draft kept from before; it takes nobody's place.
    pub(super) fn restored_window(&mut self, path: PathBuf) {
        self.add_window(WindowRef::File(path));
    }

    /// Puts `path` on screen after its review was read. The draft being left waits in its
    /// window; a waiting one comes back unless the file changed under an unedited copy.
    pub(super) fn switch_draft(&mut self, path: PathBuf, replacing: bool, cx: &mut Context<Self>) {
        let held = self
            .draft_of(&path)
            .map(|d| d.editor.read(cx))
            .is_some_and(|e| e.modified() || e.persisted() == self.review.source);
        if replacing {
            self.drop_draft(cx);
        } else if let Some(draft) = self.editor.take() {
            let listed = self.listed(&draft.path, None);
            // A draft of the comparison has no window: an edited one gets its own, and an
            // untouched one is read again when asked for.
            if !listed && draft.editor.read(cx).modified() {
                // It is being kept, not opened: it takes nobody's place.
                self.add_window(WindowRef::File(draft.path.clone()));
            }
            if listed || draft.editor.read(cx).modified() {
                self.windows.parked.push(draft);
            }
        }
        self.refocus = true;
        self.discard = None;
        self.nav.settings = false;
        self.markdown.opened(&path, &self.review.source);
        // In a comparison the files are already on screen: pressing one opens nothing new.
        self.env_shown &= self.git_view_shown();
        let waiting = self.windows.parked.iter().position(|d| d.path == path);
        match waiting.map(|at| self.windows.parked.remove(at)) {
            Some(draft) if held => {
                let unedited = !draft.editor.read(cx).modified();
                draft.editor.update(cx, |e, _| e.cover_written());
                self.editor = Some(draft);
                if unedited {
                    self.apply_review_colors(cx);
                }
                self.lsp_open(cx);
            }
            _ => self.new_draft(path.clone(), cx),
        }
        // Under the comparison the file belongs to its diff window.
        if !self.git_view_shown() {
            self.list_window(WindowRef::File(path), cx);
        }
    }

    pub(super) fn show_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.only_ai() {
            return self.chat_read(path, None, cx);
        }
        // A Rust target keeps its place in the review; any other file opens as a text.
        if let Some(index) = self.targets.iter().position(|t| t.rust == path) {
            self.drop_git_view(cx);
            self.leave_terminal(cx);
            self.refocus = true;
            self.open_at(index, None, cx);
            return;
        }
        let relative = self
            .root
            .as_ref()
            .and_then(|root| path.strip_prefix(root).ok())
            .map(Path::to_path_buf);
        match relative {
            Some(relative) => self.browse(relative, None, cx),
            None => self.open_document(None, path, None, cx),
        }
    }

    /// Opens a file the terminal named, on the line it named.
    pub(super) fn open_linked(
        &mut self,
        path: PathBuf,
        line: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if self.only_ai() {
            return self.chat_read(path, line, cx);
        }
        if line.is_none() {
            self.show_file(path, cx);
            return;
        }
        let relative = self
            .root
            .as_ref()
            .and_then(|root| path.strip_prefix(root).ok())
            .map(Path::to_path_buf);
        match relative {
            Some(relative) => self.browse(relative, line, cx),
            None => {
                self.drop_git_view(cx);
                self.leave_terminal(cx);
                self.refocus = true;
                self.open_document(None, path, line.map(crate::ui::Jump::Line), cx);
            }
        }
    }

    fn show_window(&mut self, window: WindowRef, cx: &mut Context<Self>) {
        self.nav.settings = false;
        match window {
            WindowRef::Settings => self.show_settings_window(cx),
            WindowRef::File(path) => {
                // The draft of the comparison is already this file.
                if self.editor.as_ref().is_some_and(|d| d.path == path) {
                    self.list_window(WindowRef::File(path.clone()), cx);
                }
                self.windows.last = Some(WindowRef::File(path.clone()));
                self.show_file(path, cx);
            }
            WindowRef::Diff(key) => {
                self.windows.last = Some(WindowRef::Diff(key.clone()));
                self.leave_terminal(cx);
                self.refocus = true;
                self.show_change(key, cx);
            }
            WindowRef::Tab(_) | WindowRef::Workspace(_) => {}
        }
    }

    /// The × of a window of the files bar: one holding the only view of an edit asks first.
    pub(super) fn close_file(&mut self, window: WindowRef, cx: &mut Context<Self>) {
        if self.pinned(&window) {
            return;
        }
        if self.holds_edit(&window, cx) {
            self.ask(Pending::CloseFile(window), cx);
        } else {
            self.drop_file(&window, cx);
        }
    }

    /// «Guardar» in that question: the window closes once its file is written.
    pub(super) fn save_and_close(&mut self, cx: &mut Context<Self>) {
        let Some(Pending::CloseFile(window)) = self.discard.take() else {
            return;
        };
        if let Some(path) = self.window_path(&window) {
            self.save_draft(path, None, Some(window), cx);
        }
        cx.notify();
    }

    fn holds_edit(&self, window: &WindowRef, cx: &gpui::App) -> bool {
        self.window_path(window).is_some_and(|path| {
            !self.listed(&path, Some(window))
                && self
                    .draft_of(&path)
                    .is_some_and(|d| d.editor.read(cx).modified())
        })
    }

    /// Forgets a window and its draft; a neighbor takes its place on screen.
    pub(super) fn drop_file(&mut self, window: &WindowRef, cx: &mut Context<Self>) {
        let Some(at) = self.windows.files.iter().position(|w| w == window) else {
            return;
        };
        let shown = self.active_window().as_ref() == Some(window);
        let path = self.window_path(window);
        self.windows.files.remove(at);
        if *window == WindowRef::Settings {
            self.nav.settings = false;
            let before = self.nav.before_settings.take();
            if self.nav.shows(Panel::Settings) {
                self.nav.panel = before;
            }
        }
        cx.notify();
        if let Some(path) = path.filter(|p| !self.listed(p, None)) {
            self.windows.parked.retain(|d| d.path != path);
            if self.editor.as_ref().is_some_and(|d| d.path == path) {
                self.lsp_leave();
                self.editor = None;
                self.session.begin_open();
                self.git_forget_draft();
            }
        }
        if !shown {
            return;
        }
        self.refocus = true;
        let next = self.windows.files.get(at).or(self.windows.files.last());
        if let Some(next) = next.cloned() {
            self.show_window(next, cx);
            return;
        }
        if matches!(window, WindowRef::Diff(_)) {
            self.close_git_view(cx);
        }
        if self.editor.is_none() {
            self.current = None;
            self.show_review(None, empty_review());
            self.gathered = Default::default();
            self.load_panel(cx);
            self.request_statements(cx);
        }
    }

    /// What a chord does to the file windows. False when there is none to act on.
    fn file_chord(&mut self, chord: Chord, cx: &mut Context<Self>) -> bool {
        let count = self.windows.files.len();
        if count == 0 {
            return false;
        }
        let current = self
            .active_window()
            .and_then(|a| self.windows.files.iter().position(|w| *w == a))
            .unwrap_or(0);
        let Some(place) = target_place(chord, current, count) else {
            return true;
        };
        match chord {
            Chord::Pick(_) | Chord::Step(_) => {
                self.show_window(self.windows.files[place].clone(), cx)
            }
            Chord::Swap(_) | Chord::Move(_) => {
                self.windows.files.swap(current, place);
                self.windows.files_scroll.scroll_to_item(place);
                cx.notify();
            }
        }
        true
    }

    /// Puts the dragged file window where `onto` is.
    fn drop_file_window(&mut self, dragged: &WindowRef, onto: &WindowRef, cx: &mut Context<Self>) {
        let files = &mut self.windows.files;
        let place = |w: &WindowRef| files.iter().position(|f| f == w);
        let (Some(from), Some(to)) = (place(dragged), place(onto)) else {
            return;
        };
        let moved = files.remove(from);
        files.insert(to, moved);
        cx.notify();
    }

    /// Whether the keys are going into some text, where arrows belong to the cursor.
    pub(in crate::ui) fn writing(&self, window: &Window, cx: &gpui::App) -> bool {
        self.editor.as_ref().is_some_and(|d| {
            gpui::Focusable::focus_handle(d.editor.read(cx), cx).contains_focused(window, cx)
        }) || self.nav.captures(window, cx)
            || self.surface_captures(window, cx)
            || self.find.captures(window, cx)
            || self.terminals.typing(window, cx)
            || self.prompting(window, cx)
            || self
                .nav
                .focused(window, cx)
                .is_some_and(|f| f != Field::Color)
    }

    /// Returns true when the chord was a window's and nothing else may act on it.
    pub(super) fn window_keystroke(
        &mut self,
        stroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // Over the terminal, Ctrl+W is the terminal tab's.
        if keys::pressed(Command::CloseWindow, stroke)
            && !self.terminals.shown
            && (!self.only_ai() || self.chat_in_settings())
            && let Some(window) = self.active_window()
        {
            self.close_file(window, cx);
            return true;
        }
        if self.windows.menu.take().is_some() {
            cx.notify();
            if stroke.key == "escape" {
                return true;
            }
        }
        let us = cx.keyboard_layout().name().contains("US");
        let Some((bar, chord)) = window_chord(stroke, us) else {
            return false;
        };
        match bar {
            Bar::Terminals => self.tab_chord(chord, window, cx),
            Bar::Files if self.only_ai() => false,
            Bar::Files => {
                let arrow = matches!(chord, Chord::Step(_) | Chord::Move(_))
                    && matches!(&*stroke.key, "left" | "right" | "up" | "down");
                !(arrow && self.writing(window, cx)) && self.file_chord(chord, cx)
            }
        }
    }

    pub(super) fn pinned(&self, window: &WindowRef) -> bool {
        self.windows.pinned.contains(window)
    }

    pub(super) fn toggle_pin(&mut self, window: WindowRef, cx: &mut Context<Self>) {
        match self.windows.pinned.iter().position(|w| *w == window) {
            Some(at) => {
                self.windows.pinned.remove(at);
            }
            None => self.windows.pinned.push(window),
        }
        cx.notify();
    }

    /// A pinned file that was renamed or moved stays pinned.
    pub(super) fn move_pins(&mut self, moved: impl Fn(&Path) -> Option<PathBuf>) {
        for window in &mut self.windows.pinned {
            if let WindowRef::File(path) = window
                && let Some(to) = moved(path)
            {
                *path = to;
            }
        }
    }

    /// Closes every other window of the same bar that is not pinned. An edited file stays,
    /// as there is one question to ask and it could be about many.
    pub(super) fn close_others(&mut self, keep: WindowRef, cx: &mut Context<Self>) {
        match keep {
            keep @ (WindowRef::File(_) | WindowRef::Diff(_) | WindowRef::Settings) => {
                // The kept one goes on screen first, so no other takes its place meanwhile.
                self.show_window(keep.clone(), cx);
                for window in self.windows.files.clone() {
                    if window != keep && !self.pinned(&window) && !self.holds_edit(&window, cx) {
                        self.drop_file(&window, cx);
                    }
                }
            }
            WindowRef::Tab(keep) => {
                let others: Vec<u64> = self
                    .terminals
                    .session_of(keep)
                    .and_then(|id| self.terminals.sessions.get(id))
                    .into_iter()
                    .flat_map(|s| &s.tabs)
                    .map(|t| t.id)
                    .filter(|tab| *tab != keep)
                    .collect();
                self.close_tabs(others, cx);
            }
            WindowRef::Workspace(_) => {}
        }
    }

    /// The button that pins a window, lit while it is.
    pub(super) fn pin_button(&self, window: WindowRef, cx: &mut Context<Self>) -> Stateful<Div> {
        let color = if self.pinned(&window) {
            ink::amber()
        } else {
            ink::muted()
        };
        let id = match &window {
            WindowRef::Settings => ("pin-settings", 0),
            WindowRef::Tab(tab) => ("pin-tab", *tab as usize),
            file => {
                let place = self.windows.files.iter().position(|w| w == file);
                ("pin-file", place.unwrap_or(0))
            }
        };
        row()
            .id(id)
            .flex_none()
            .size(zpx(22.))
            .justify_center()
            .rounded(zpx(4.))
            .hover(|s| s.bg(rgb(ink::hover_strong())))
            .on_click(cx.listener(move |v, _, _, cx| {
                cx.stop_propagation();
                v.toggle_pin(window.clone(), cx);
            }))
            .child(icon(Icon::Pin, color))
    }

    pub(super) fn open_window_menu(
        &mut self,
        window: WindowRef,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.close_file_menu();
        self.close_explorer_menu();
        self.windows.menu = Some((at, window));
        cx.notify();
    }

    /// Puts `to` where `from` is, pinned if it was.
    pub(super) fn windows_renamed(&mut self, from: WindowRef, to: WindowRef) {
        let bar = &mut self.windows;
        if bar.files.contains(&to) {
            bar.files.retain(|w| *w != from);
        }
        for window in bar
            .files
            .iter_mut()
            .chain(&mut bar.pinned)
            .chain(&mut bar.last)
        {
            if *window == from {
                *window = to.clone();
            }
        }
    }

    pub(super) fn close_window_menu(&mut self) {
        self.windows.menu = None;
    }

    pub(super) fn window_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (at, window) = self.windows.menu.clone()?;
        if let WindowRef::Workspace(id) = window {
            return Some(context_menu(at, self.workspace_menu(id, cx)));
        }
        let pinned = self.pinned(&window);
        let pin = if pinned {
            tr("Desanclar", "Unpin")
        } else {
            tr("Anclar", "Pin")
        };
        let own = match window {
            WindowRef::Tab(_) => (Entry::Rename, "window-rename", tr("Renombrar", "Rename")),
            _ => (
                Entry::CopyPath,
                "window-path",
                tr("Copiar ruta", "Copy path"),
            ),
        };
        // Settings has no path to copy.
        let own = (window != WindowRef::Settings).then_some((own.0, own.1, own.2, true));
        let entries = own.into_iter().chain([
            (Entry::Pin, "window-pin", pin, true),
            (Entry::Close, "window-close", tr("Cerrar", "Close"), !pinned),
            (
                Entry::CloseOthers,
                "window-close-others",
                tr("Cerrar las demás", "Close others"),
                true,
            ),
        ]);
        Some(context_menu(at, self.menu_of(entries, cx)))
    }

    /// The menu of a terminal in the side list.
    fn workspace_menu(&self, id: u64, cx: &mut Context<Self>) -> Stateful<Div> {
        // A pinned tab keeps its terminal.
        let closable = self.terminals.sessions.get(id).is_some_and(|session| {
            !session
                .tabs
                .iter()
                .any(|t| self.pinned(&WindowRef::Tab(t.id)))
        });
        let entries = [
            (
                Entry::Rename,
                "window-rename",
                tr("Renombrar", "Rename"),
                true,
            ),
            (
                Entry::MoveFirst,
                "workspace-first",
                tr("Mover al principio", "Move to start"),
                true,
            ),
            (
                Entry::MoveLast,
                "workspace-last",
                tr("Mover al final", "Move to end"),
                true,
            ),
            (
                Entry::Close,
                "window-close",
                tr("Cerrar", "Close"),
                closable,
            ),
        ];
        self.menu_of(entries, cx)
    }

    fn menu_of(
        &self,
        entries: impl IntoIterator<Item = (Entry, &'static str, &'static str, bool)>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut panel = menu_panel("window-menu").on_mouse_down_out(cx.listener(|v, _, _, cx| {
            v.close_window_menu();
            cx.notify();
        }));
        for (entry, id, label, on) in entries {
            panel = panel.child(menu_entry(id, label, on).when(on, |el| {
                el.on_click(
                    cx.listener(move |v, _, window, cx| v.choose_window_entry(entry, window, cx)),
                )
            }));
        }
        panel
    }

    fn choose_window_entry(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, target)) = self.windows.menu.take() else {
            return;
        };
        cx.notify();
        match (entry, target) {
            (Entry::Pin, target) => self.toggle_pin(target, cx),
            (Entry::CloseOthers, target) => self.close_others(target, cx),
            (Entry::Close, WindowRef::Tab(tab)) => self.close_tab(tab, cx),
            (Entry::Close, WindowRef::Workspace(id)) => self.request_close_terminal(id, cx),
            (Entry::Close, file) => self.close_file(file, cx),
            (Entry::CopyPath, file) => {
                if let Some(path) = self.window_path(&file) {
                    cx.write_to_clipboard(ClipboardItem::new_string(path.display().to_string()));
                }
            }
            (Entry::Rename, WindowRef::Tab(tab)) => self.name_tab(tab, window, cx),
            (Entry::Rename, WindowRef::Workspace(id)) => self.name_terminal(id, window, cx),
            (Entry::MoveFirst, WindowRef::Workspace(id)) => self.move_terminal(id, false, cx),
            (Entry::MoveLast, WindowRef::Workspace(id)) => self.move_terminal(id, true, cx),
            _ => {}
        }
    }

    fn settings_window_tab(
        &self,
        place: usize,
        active: Option<&WindowRef>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let window = WindowRef::Settings;
        let name = tr("Configuración", "Settings").to_string();
        let dragged = DraggedFile {
            window: window.clone(),
            name: name.clone(),
            grabbed: Default::default(),
        };
        window_tab(("file-window", place), place, active == Some(&window))
            .flex_1()
            .min_w(zpx(MIN_WINDOW))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|v, e: &gpui::MouseDownEvent, _, cx| {
                    v.open_window_menu(WindowRef::Settings, e.position, cx)
                }),
            )
            .on_click(cx.listener(|v, _, w, cx| v.open_settings(w, cx)))
            .on_drag(dragged, |dragged, at, _, cx| {
                cx.new(|_| dragged.preview(at))
            })
            .drag_over::<DraggedFile>(|s, _, _, _| s.bg(rgb(ink::hover_strong())))
            .on_drop(cx.listener(|v, dragged: &DraggedFile, _, cx| {
                v.drop_file_window(&dragged.window, &WindowRef::Settings, cx)
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|v, _, _, cx| v.close_file(WindowRef::Settings, cx)),
            )
            .child(icon(Icon::Settings, ink::muted()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(tr("Configuración", "Settings")),
            )
            .child(self.pin_button(window.clone(), cx))
            .children((!self.pinned(&window)).then(|| {
                row()
                    .id(("close-file", place))
                    .flex_none()
                    .size(zpx(22.))
                    .justify_center()
                    .rounded(zpx(4.))
                    .hover(|s| s.bg(rgb(ink::hover_strong())))
                    .on_click(cx.listener(|v, _, _, cx| {
                        cx.stop_propagation();
                        v.close_file(WindowRef::Settings, cx);
                    }))
                    .child(icon(Icon::Close, ink::muted()))
            }))
    }

    /// The bar of open files, with what concerns the one on screen at its right.
    pub(super) fn file_bar(&self, aside: Option<Div>, cx: &mut Context<Self>) -> Option<Div> {
        let tools = self.action_buttons(cx);
        if self.windows.files.is_empty() && tools.is_empty() {
            return None;
        }
        let active = self.active_window();
        let paths: Vec<PathBuf> = {
            let mut all: Vec<PathBuf> = self
                .windows
                .files
                .iter()
                .filter_map(|w| self.window_path(w))
                .collect();
            all.sort();
            all.dedup();
            all
        };
        let mut tabs = strip("file-windows", &self.windows.files_scroll)
            .h(zpx(35.))
            .min_w(zpx(MIN_WINDOW));
        for (place, window) in self.windows.files.iter().enumerate() {
            if *window == WindowRef::Settings {
                tabs = tabs.child(self.settings_window_tab(place, active.as_ref(), cx));
                continue;
            }
            let Some(path) = self.window_path(window) else {
                continue;
            };
            let badge = match window {
                WindowRef::Diff((Group::Staged, _)) => Some("diff · staged"),
                WindowRef::Diff(_) => Some("diff"),
                _ => None,
            };
            // What is staged is not the file being edited.
            let modified = !matches!(window, WindowRef::Diff((Group::Staged, _)))
                && self
                    .draft_of(&path)
                    .is_some_and(|d| d.editor.read(cx).modified());
            let pinned = self.pinned(window);
            let (open, middle, close, menu) = (
                window.clone(),
                window.clone(),
                window.clone(),
                window.clone(),
            );
            let name = label(&path, &paths);
            let dragged = DraggedFile {
                window: window.clone(),
                name: name.clone(),
                grabbed: Default::default(),
            };
            let onto = window.clone();
            tabs = tabs.child(
                window_tab(
                    ("file-window", place),
                    place,
                    active.as_ref() == Some(window),
                )
                // The files share the width of the bar.
                .flex_1()
                .min_w(zpx(MIN_WINDOW))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |v, e: &gpui::MouseDownEvent, _, cx| {
                        v.open_window_menu(menu.clone(), e.position, cx)
                    }),
                )
                .on_click(cx.listener(move |v, _, _, cx| v.show_window(open.clone(), cx)))
                .on_drag(dragged, |dragged, at, _, cx| {
                    cx.new(|_| dragged.preview(at))
                })
                .drag_over::<DraggedFile>(|s, _, _, _| s.bg(rgb(ink::hover_strong())))
                .on_drop(cx.listener(move |v, dragged: &DraggedFile, _, cx| {
                    v.drop_file_window(&dragged.window, &onto, cx)
                }))
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |v, _, _, cx| v.close_file(middle.clone(), cx)),
                )
                .child(file_icon(&path))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(self.mono)
                        .child(name),
                )
                .children(badge.map(|badge| {
                    div()
                        .flex_none()
                        .px(zpx(5.))
                        .rounded(zpx(4.))
                        .border_1()
                        .border_color(rgb(ink::line()))
                        .text_size(zpx(11.))
                        .text_color(rgb(ink::amber()))
                        .child(badge)
                }))
                .when(modified, |el| el.child(unsaved_dot()))
                .child(self.pin_button(window.clone(), cx))
                .children((!pinned).then(|| {
                    row()
                        .id(("close-file", place))
                        .flex_none()
                        .size(zpx(22.))
                        .justify_center()
                        .rounded(zpx(4.))
                        .hover(|s| s.bg(rgb(ink::hover_strong())))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            cx.stop_propagation();
                            v.close_file(close.clone(), cx);
                        }))
                        .child(icon(Icon::Close, ink::muted()))
                })),
            );
        }
        Some(
            row()
                .flex_none()
                // In a narrow window the buttons go under the files instead of hiding them.
                .flex_wrap()
                .min_h(zpx(36.))
                .bg(rgb(ink::panel()))
                .border_b_1()
                .border_color(rgb(ink::line()))
                .child(tabs)
                .children(aside.map(|aside| aside.flex_none().px(zpx(10.))))
                .when(!tools.is_empty(), |el| {
                    el.child(
                        row()
                            .flex_none()
                            .ml_auto()
                            .gap(zpx(4.))
                            .px(zpx(6.))
                            .children(tools),
                    )
                }),
        )
    }
}

/// The mark of a file with unsaved changes.
pub(super) fn unsaved_dot() -> Div {
    div().flex_none().text_color(rgb(ink::white())).child("●")
}

/// The body of the question before closing an edited file.
pub(super) fn close_body(window: &WindowRef) -> String {
    let file = match window {
        WindowRef::File(path) | WindowRef::Diff((_, path)) => path.display().to_string(),
        WindowRef::Tab(_) | WindowRef::Settings | WindowRef::Workspace(_) => String::new(),
    };
    localize!(
        "¿Guardar los cambios de {file} antes de cerrarlo?",
        "Save the changes to {file} before closing it?"
    )
}

pub(super) fn close_label() -> &'static str {
    tr("Cerrar sin guardar", "Close without saving")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_speaks_to_the_files_alt_to_the_terminals_and_shift_moves_them() {
        let chord =
            |keys: &'static str, us| window_chord(&Keystroke::parse(keys).expect("keystroke"), us);
        assert_eq!(chord("ctrl-1", true), Some((Bar::Files, Chord::Pick(0))));
        assert_eq!(chord("alt-9", true), Some((Bar::Terminals, Chord::Pick(8))));
        assert_eq!(
            chord("ctrl-left", true),
            Some((Bar::Files, Chord::Step(-1)))
        );
        assert_eq!(
            chord("alt-shift-right", true),
            Some((Bar::Terminals, Chord::Move(1)))
        );
        // Shift and a digit arrive as the symbol of that key, which depends on the layout.
        assert_eq!(chord("ctrl-@", true), Some((Bar::Files, Chord::Swap(1))));
        assert_eq!(chord("alt-&", true), Some((Bar::Terminals, Chord::Swap(6))));
        assert_eq!(
            chord("alt-&", false),
            Some((Bar::Terminals, Chord::Swap(5)))
        );
        assert_eq!(
            chord("ctrl-shift-3", true),
            Some((Bar::Files, Chord::Swap(2)))
        );
        for keys in ["1", "ctrl-alt-1", "ctrl-0", "ctrl-c", "alt-up", "left"] {
            assert_eq!(chord(keys, true), None, "{keys}");
        }
    }

    #[test]
    fn a_dragged_window_takes_the_place_it_is_dropped_on_and_the_rest_shift() {
        let moved = |from, to| {
            let mut bar = vec!['a', 'b', 'c', 'd'];
            for place in drag_steps(from, to) {
                let at = bar.iter().position(|w| *w == ['a', 'b', 'c', 'd'][from]);
                bar.swap(at.expect("dragged"), place);
            }
            bar.into_iter().collect::<String>()
        };
        assert_eq!(moved(0, 2), "bcad");
        assert_eq!(moved(3, 1), "adbc");
        assert_eq!(moved(2, 2), "abcd");
    }

    #[test]
    fn stepping_goes_round_and_a_place_that_is_not_there_is_nowhere() {
        assert_eq!(target_place(Chord::Step(1), 2, 3), Some(0));
        assert_eq!(target_place(Chord::Move(-1), 0, 3), Some(2));
        assert_eq!(target_place(Chord::Pick(3), 0, 3), None);
        assert_eq!(target_place(Chord::Step(1), 0, 0), None);
    }
}
