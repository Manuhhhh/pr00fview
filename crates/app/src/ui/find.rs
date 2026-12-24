//! Find and replace in the open file: a bar over the editor, opened with Ctrl+F.
use super::*;
use crate::ui::keys;
use crate::ui::theme::ink;
use gpui::KeystrokeEvent;
use pr00fview_core::domain::keymap::Command;
use std::ops::Range;

pub(super) struct Find {
    pub(super) open: bool,
    /// The second row, with the replacement.
    pub(super) replacing: bool,
    pub(super) query: Entity<editor::Editor>,
    pub(super) with: Entity<editor::Editor>,
}

impl Find {
    pub(super) fn new(cx: &mut Context<ReviewView>) -> Self {
        let query = cx.new(editor::Editor::search_input);
        let with = cx.new(editor::Editor::search_input);
        // Typing a keyword jumps to it.
        cx.subscribe(&query, |v, _, _: &editor::TextChanged, cx| v.find_jump(cx))
            .detach();
        Self {
            open: false,
            replacing: false,
            query,
            with,
        }
    }

    /// One of the bar's inputs has the keyboard.
    pub(super) fn captures(&self, window: &Window, cx: &App) -> bool {
        self.open
            && [&self.query, &self.with]
                .iter()
                .any(|input| input.focus_handle(cx).is_focused(window))
    }
}

impl ReviewView {
    /// `Some(true)`: the key was the bar's. `Some(false)`: it is text for one of its inputs.
    pub(super) fn find_key(
        &mut self,
        event: &KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let key = event.keystroke.key.as_str();
        if self.terminals.shown || self.draft_hidden() || self.editor.is_none() {
            return None;
        }
        if keys::pressed(Command::Find, &event.keystroke) {
            self.open_find(window, cx);
            return Some(true);
        }
        if !self.find.captures(window, cx) {
            return None;
        }
        // Another key chosen for the previous or the next match is as good as Enter.
        let back = keys::pressed(Command::FindPrevious, &event.keystroke);
        let next = keys::pressed(Command::FindNext, &event.keystroke);
        match key {
            _ if keys::pressed(Command::Save, &event.keystroke) => None,
            "escape" => {
                self.close_find(window, cx);
                Some(true)
            }
            _ if back || next || key == "enter" => {
                if self.find.with.focus_handle(cx).is_focused(window) {
                    self.find_replace(cx);
                } else {
                    self.find_step(back, cx);
                }
                Some(true)
            }
            _ => Some(false),
        }
    }

    /// Opens the bar, taking a one-line selection as the keyword.
    fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &self.editor else {
            return;
        };
        let editor = draft.editor.read(cx);
        let selected = editor.text()[editor.selection()].to_string();
        // What it finds is selected in the text.
        self.markdown.show_text(&draft.path);
        self.find.open = true;
        if !selected.is_empty() && !selected.contains('\n') {
            self.find.query.update(cx, |input, cx| {
                input.clear_query(cx);
                input.type_text(&selected, cx);
            });
        }
        window.focus(&self.find.query.focus_handle(cx), cx);
        cx.notify();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find.open = false;
        if let Some(draft) = &self.editor {
            window.focus(&draft.editor.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// The matches in the open file and its selection.
    fn matches(&self, cx: &App) -> Option<(editor::Found, Range<usize>)> {
        let editor = self.editor.as_ref()?.editor.read(cx);
        let query = self.find.query.read(cx).text();
        Some((editor.occurrences(query), editor.selection()))
    }

    fn show_match(&mut self, found: Option<Range<usize>>, cx: &mut Context<Self>) {
        if let (Some(range), Some(draft)) = (found, &self.editor) {
            draft
                .editor
                .update(cx, |editor, cx| editor.select_range(range, cx));
        }
        cx.notify();
    }

    /// The first match from the selection on, so typing more of a word stays on it.
    fn find_jump(&mut self, cx: &mut Context<Self>) {
        if !self.find.open {
            return;
        }
        if let Some((found, at)) = self.matches(cx) {
            let next = found.iter().find(|m| m.start >= at.start);
            self.show_match(next.or(found.first()).cloned(), cx);
        }
    }

    /// The next or previous match, going around at the ends.
    pub(super) fn find_step(&mut self, backwards: bool, cx: &mut Context<Self>) {
        let Some((found, at)) = self.matches(cx) else {
            return;
        };
        let next = if backwards {
            let before = found.iter().rev().find(|m| m.end <= at.start);
            before.or(found.last())
        } else {
            let after = found.iter().find(|m| m.start >= at.end);
            after.or(found.first())
        };
        self.show_match(next.cloned(), cx);
    }

    /// Replaces the selected match and goes on; without one selected, only goes to it.
    pub(super) fn find_replace(&mut self, cx: &mut Context<Self>) {
        let Some((found, at)) = self.matches(cx) else {
            return;
        };
        if found.contains(&at)
            && let Some(draft) = &self.editor
        {
            let with = self.find.with.read(cx).text().to_string();
            draft.editor.update(cx, |editor, cx| {
                editor.select_range(at, cx);
                editor.type_text(&with, cx);
            });
        }
        self.find_step(false, cx);
    }

    pub(super) fn find_bar(&self, cx: &mut Context<Self>) -> Div {
        let count = match self.matches(cx) {
            _ if self.find.query.read(cx).text().is_empty() => String::new(),
            Some((found, at)) if !found.is_empty() => match found.iter().position(|m| *m == at) {
                Some(n) => format!("{}/{}", n + 1, found.len()),
                None => localize!("{} resultados", "{} results", found.len()),
            },
            _ => tr("Sin resultados", "No results").into(),
        };
        let input = |input: &Entity<editor::Editor>| {
            div()
                .w(zpx(240.))
                .h(zpx(26.))
                .px(zpx(6.))
                .overflow_hidden()
                .rounded(zpx(4.))
                .border_1()
                .border_color(rgb(ink::line()))
                .bg(rgb(ink::page()))
                .child(input.clone())
        };
        let label = |text| div().w(zpx(70.)).text_color(rgb(ink::muted())).child(text);
        let bar_row = || row().px(zpx(8.)).py(zpx(3.)).gap(zpx(8.));
        let toggle = if self.find.replacing { "⌄" } else { "›" };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .bg(rgb(ink::panel()))
            .border_b_1()
            .border_color(rgb(ink::line()))
            .child(
                bar_row()
                    .child(
                        small_button("find-toggle", toggle.into(), true).on_click(cx.listener(
                            |v, _, _, cx| {
                                v.find.replacing = !v.find.replacing;
                                cx.notify();
                            },
                        )),
                    )
                    .child(label(tr("Buscar", "Find")))
                    .child(input(&self.find.query))
                    .child(
                        div()
                            .min_w(zpx(90.))
                            .text_color(rgb(ink::muted()))
                            .child(count),
                    )
                    .child(
                        small_button("find-previous", "↑".into(), true)
                            .on_click(cx.listener(|v, _, _, cx| v.find_step(true, cx))),
                    )
                    .child(
                        small_button("find-next", "↓".into(), true)
                            .on_click(cx.listener(|v, _, _, cx| v.find_step(false, cx))),
                    )
                    .child(
                        small_button("find-close", "×".into(), true)
                            .on_click(cx.listener(|v, _, w, cx| v.close_find(w, cx))),
                    ),
            )
            .when(self.find.replacing, |el| {
                el.child(
                    bar_row()
                        .pl(zpx(40.))
                        .child(label(tr("Reemplazar", "Replace")))
                        .child(input(&self.find.with))
                        .child(
                            small_button("find-replace", tr("Reemplazar", "Replace").into(), true)
                                .on_click(cx.listener(|v, _, _, cx| v.find_replace(cx))),
                        ),
                )
            })
    }
}
