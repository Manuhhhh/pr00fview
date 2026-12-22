//! The numbered window bars: one for the open files and one for the terminal's tabs.
use super::{
    Draft, Pending, ReviewView, empty_review, navigation::Field, panes::filename, style::*,
    theme::ink, tr,
};
use crate::language::localize;
use gpui::{
    Context, Div, InteractiveElement as _, Keystroke, MouseButton, ParentElement as _,
    ScrollHandle, Stateful, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, rgb,
};
use std::path::{Path, PathBuf};

use super::settings::zpx;

/// Narrower than this a window is hard to press: the bar scrolls sideways instead.
pub(super) const MIN_WINDOW: f32 = 150.;

/// The open files, in bar order. The one on screen lives in `ReviewView::editor`; the
/// others wait here with their drafts.
#[derive(Default)]
pub(super) struct Windows {
    pub(super) files: Vec<PathBuf>,
    pub(super) parked: Vec<Draft>,
    /// The draft being left was discarded on purpose: it does not wait in its window.
    pub(super) replacing: bool,
    files_scroll: ScrollHandle,
    pub(super) tabs_scroll: ScrollHandle,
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

/// `us` is whether the keyboard layout is the US one, which decides the shifted digits.
pub(super) fn window_chord(stroke: &Keystroke, us: bool) -> Option<(Bar, Chord)> {
    let held = stroke.modifiers;
    if held.control == held.alt || held.platform || held.function {
        return None;
    }
    let bar = if held.control {
        Bar::Files
    } else {
        Bar::Terminals
    };
    let chord = match stroke.key.as_str() {
        "left" if held.shift => Chord::Move(-1),
        "right" if held.shift => Chord::Move(1),
        "left" => Chord::Step(-1),
        "right" => Chord::Step(1),
        key => match key.parse::<usize>() {
            Ok(n @ 1..=9) if held.shift => Chord::Swap(n - 1),
            Ok(n @ 1..=9) => Chord::Pick(n - 1),
            Ok(_) => return None,
            Err(_) => Chord::Swap(shifted_digit(key, us)?),
        },
    };
    Some((bar, chord))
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

/// A strip of windows of equal width, scrolling sideways without a bar when they no
/// longer fit.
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
        .flex_1()
        .min_w(zpx(MIN_WINDOW))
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
            self.windows.parked.push(draft);
        }
        self.refocus = true;
        self.discard = None;
        let waiting = self.windows.parked.iter().position(|d| d.path == path);
        match waiting.map(|at| self.windows.parked.remove(at)) {
            Some(draft) if held => {
                let unedited = !draft.editor.read(cx).modified();
                self.editor = Some(draft);
                if unedited {
                    self.apply_review_colors(cx);
                }
                self.lsp_open(cx);
            }
            _ => self.new_draft(path.clone(), cx),
        }
        let at = match self.windows.files.iter().position(|p| *p == path) {
            Some(at) => at,
            None => {
                self.windows.files.push(path);
                self.windows.files.len() - 1
            }
        };
        self.windows.files_scroll.scroll_to_item(at);
    }

    fn show_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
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

    /// The × of a file window: an edited one asks first.
    pub(super) fn close_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self
            .draft_of(&path)
            .is_some_and(|d| d.editor.read(cx).modified())
        {
            self.ask(Pending::CloseFile(path), cx);
        } else {
            self.drop_file(&path, cx);
        }
    }

    /// Forgets a file window and its draft; a neighbor takes its place on screen.
    pub(super) fn drop_file(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(at) = self.windows.files.iter().position(|p| p == path) else {
            return;
        };
        self.windows.files.remove(at);
        self.windows.parked.retain(|d| d.path != path);
        cx.notify();
        if !self.editor.as_ref().is_some_and(|d| d.path == path) {
            return;
        }
        self.lsp_leave();
        self.editor = None;
        self.refocus = true;
        self.epoch += 1;
        let next = self.windows.files.get(at).or(self.windows.files.last());
        if let Some(next) = next.cloned() {
            self.show_file(next, cx);
        } else {
            self.current = None;
            self.show_review(None, empty_review());
            self.gathered = Default::default();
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
            .editor
            .as_ref()
            .and_then(|d| self.windows.files.iter().position(|p| *p == d.path))
            .unwrap_or(0);
        let Some(place) = target_place(chord, current, count) else {
            return true;
        };
        match chord {
            Chord::Pick(_) | Chord::Step(_) => {
                self.show_file(self.windows.files[place].clone(), cx)
            }
            Chord::Swap(_) | Chord::Move(_) => {
                self.windows.files.swap(current, place);
                self.windows.files_scroll.scroll_to_item(place);
                cx.notify();
            }
        }
        true
    }

    /// Whether the keys are going into some text, where arrows belong to the cursor.
    fn writing(&self, window: &Window, cx: &gpui::App) -> bool {
        self.editor.as_ref().is_some_and(|d| {
            gpui::Focusable::focus_handle(d.editor.read(cx), cx).contains_focused(window, cx)
        }) || self.nav.captures(window, cx)
            || self.find.captures(window, cx)
            || self.terminals.typing(window, cx)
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
        if stroke.key == "w"
            && stroke.modifiers == gpui::Modifiers::control()
            && !self.terminals.shown
            && let Some(path) = self.editor.as_ref().map(|d| d.path.clone())
        {
            self.close_file(path, cx);
            return true;
        }
        let us = cx.keyboard_layout().name().contains("US");
        let Some((bar, chord)) = window_chord(stroke, us) else {
            return false;
        };
        match bar {
            Bar::Terminals => self.tab_chord(chord, window, cx),
            Bar::Files => {
                let arrow = matches!(chord, Chord::Step(_) | Chord::Move(_));
                !(arrow && self.writing(window, cx)) && self.file_chord(chord, cx)
            }
        }
    }

    /// The bar of open files, with what concerns the one on screen at its right.
    pub(super) fn file_bar(&self, aside: Option<Div>, cx: &mut Context<Self>) -> Option<Div> {
        if self.windows.files.is_empty() {
            return None;
        }
        let shown = !self.terminals.shown;
        let mut tabs = strip("file-windows", &self.windows.files_scroll);
        for (place, path) in self.windows.files.iter().enumerate() {
            let active = shown && self.editor.as_ref().is_some_and(|d| d.path == *path);
            let modified = self
                .draft_of(path)
                .is_some_and(|d| d.editor.read(cx).modified());
            let (open, middle, close) = (path.clone(), path.clone(), path.clone());
            tabs = tabs.child(
                window_tab(("file-window", place), place, active)
                    .on_click(cx.listener(move |v, _, _, cx| v.show_file(open.clone(), cx)))
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |v, _, _, cx| v.close_file(middle.clone(), cx)),
                    )
                    .child(file_icon(path))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(self.mono)
                            .child(label(path, &self.windows.files)),
                    )
                    .when(modified, |el| {
                        el.child(div().flex_none().text_color(rgb(ink::amber())).child("●"))
                    })
                    .child(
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
                            .child(icon(Icon::Close, ink::muted())),
                    ),
            );
        }
        Some(
            row()
                .flex_none()
                .h(zpx(36.))
                .bg(rgb(ink::panel()))
                .border_b_1()
                .border_color(rgb(ink::line()))
                .child(tabs)
                .children(aside.map(|aside| aside.flex_none().px(zpx(10.)))),
        )
    }
}

/// The body of the question before closing an edited file.
pub(super) fn close_body(path: &Path) -> String {
    let file = path.display();
    localize!(
        "Se perderán los cambios sin guardar de {file}.",
        "Unsaved changes to {file} will be lost."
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
    fn stepping_goes_round_and_a_place_that_is_not_there_is_nowhere() {
        assert_eq!(target_place(Chord::Step(1), 2, 3), Some(0));
        assert_eq!(target_place(Chord::Move(-1), 0, 3), Some(2));
        assert_eq!(target_place(Chord::Pick(3), 0, 3), None);
        assert_eq!(target_place(Chord::Step(1), 0, 0), None);
    }
}
