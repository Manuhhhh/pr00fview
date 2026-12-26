//! Selecting what the integrated chat shows, across its paragraphs and messages.

use super::*;
use gpui::{AnyElement, HighlightStyle, MouseButton, StyledText, combine_highlights};
use gpui::{Entity, SharedString};
use std::{cell::RefCell, collections::BTreeMap, ops::Range};

/// A byte of the text painted `nth` in the entry at `place`.
type Spot = (usize, usize, usize);

#[derive(Default)]
pub(in crate::ui) struct Marked {
    /// Where the press was and where the drag is now.
    ends: Option<(Spot, Spot)>,
    /// What was painted last, in the order it reads.
    painted: RefCell<BTreeMap<(usize, usize), SharedString>>,
    dragging: bool,
}

impl Marked {
    /// Forgets the selection, which is of the conversation that was on screen.
    pub(super) fn clear(&mut self) {
        self.ends = None;
        self.dragging = false;
    }

    /// Forgets what was painted, before painting again.
    pub(super) fn repaint(&self) {
        self.painted.borrow_mut().clear();
    }

    /// The bytes of a text that are selected.
    fn within(&self, key: (usize, usize), text: &str) -> Option<Range<usize>> {
        let (anchor, head) = self.ends?;
        let (start, end) = (anchor.min(head), anchor.max(head));
        if key < (start.0, start.1) || key > (end.0, end.1) {
            return None;
        }
        // The text may have changed since: an old offset can fall inside a character.
        let from = match key == (start.0, start.1) {
            true => text.floor_char_boundary(start.2.min(text.len())),
            false => 0,
        };
        let to = match key == (end.0, end.1) {
            true => text.floor_char_boundary(end.2.min(text.len())),
            false => text.len(),
        };
        (from < to).then_some(from..to)
    }

    /// The selected text as it reads on screen.
    pub(in crate::ui) fn text(&self) -> Option<String> {
        let painted = self.painted.borrow();
        let parts: Vec<&str> = painted
            .iter()
            .filter_map(|(&key, text)| Some(&text[self.within(key, text)?]))
            .collect();
        (!parts.is_empty()).then(|| parts.join("\n"))
    }

    fn press(&mut self, key: (usize, usize), at: usize, word: Option<Range<usize>>) {
        let (from, to) = word.map_or((at, at), |word| (word.start, word.end));
        self.ends = Some(((key.0, key.1, from), (key.0, key.1, to)));
        self.dragging = true;
    }

    fn drag(&mut self, key: (usize, usize), at: usize) {
        if let Some((_, head)) = &mut self.ends
            && self.dragging
        {
            *head = (key.0, key.1, at);
        }
    }
}

/// The word around the byte `at`, which a double press takes.
fn word(text: &str, at: usize) -> Range<usize> {
    let part = |c: char| c.is_alphanumeric() || c == '_';
    let at = text.floor_char_boundary(at.min(text.len()));
    let start = text[..at].rfind(|c| !part(c));
    let start = start.map_or(0, |i| {
        i + text[i..].chars().next().map_or(1, char::len_utf8)
    });
    let end = text[at..].find(|c| !part(c)).map_or(text.len(), |i| at + i);
    start..end.max(start)
}

impl ReviewView {
    /// A text of the conversation that can be selected. `styles` are its own, `wrap` is
    /// what draws it.
    pub(in crate::ui) fn selectable(
        &self,
        view: &Entity<ReviewView>,
        key: (usize, usize),
        content: SharedString,
        styles: Vec<(Range<usize>, HighlightStyle)>,
        wrap: impl FnOnce(StyledText) -> AnyElement,
    ) -> Div {
        let marked = &self.terminals.talks.marked;
        marked.painted.borrow_mut().insert(key, content.clone());
        let styles = match marked.within(key, &content) {
            Some(range) => {
                let selected = HighlightStyle {
                    background_color: Some(rgb(theme::editor().diff_selection).into()),
                    ..Default::default()
                };
                combine_highlights(styles, [(range, selected)]).collect()
            }
            None => styles,
        };
        let text = StyledText::new(content.clone()).with_highlights(styles);
        let (pressed, dragged) = (text.layout().clone(), text.layout().clone());
        let (down, moved, up) = (view.clone(), view.clone(), view.clone());
        let out = view.clone();
        div()
            .w_full()
            .min_w_0()
            .cursor_text()
            .on_mouse_down(MouseButton::Left, move |e, window, cx| {
                // The keys stay with the box of the prompt, which also copies this.
                window.prevent_default();
                let at = pressed.index_for_position(e.position);
                let at = at.unwrap_or_else(|nearest| nearest);
                let taken = (e.click_count > 1).then(|| word(&content, at));
                down.update(cx, |v, cx| {
                    v.terminals.talks.marked.press(key, at, taken);
                    cx.notify();
                });
            })
            .on_mouse_move(move |e, _, cx| {
                if e.pressed_button == Some(MouseButton::Left) {
                    let at = dragged.index_for_position(e.position);
                    let at = at.unwrap_or_else(|nearest| nearest);
                    moved.update(cx, |v, cx| {
                        v.terminals.talks.marked.drag(key, at);
                        cx.notify();
                    });
                }
            })
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                up.update(cx, |v, _| v.terminals.talks.marked.dragging = false);
            })
            // A release away from any text ends the drag too.
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                out.update(cx, |v, _| v.terminals.talks.marked.dragging = false);
            })
            .child(wrap(text))
    }

    /// Copies what is selected in the conversation on screen; false when nothing is.
    pub(in crate::ui) fn chat_copy(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((.., input)) = self.chat_talk() else {
            return false;
        };
        // What is selected in the box is copied by the box.
        if input.read(cx).has_selection() {
            return false;
        }
        let Some(text) = self.terminals.talks.marked.text() else {
            return false;
        };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn painted() -> Marked {
        let marked = Marked::default();
        marked.painted.borrow_mut().extend([
            ((0, 0), SharedString::from("first one")),
            ((1, 0), SharedString::from("then this")),
            ((1, 1), SharedString::from("and last")),
        ]);
        marked
    }

    #[test]
    fn a_drag_across_messages_reads_in_order_whichever_way_it_went() {
        let mut marked = painted();
        assert_eq!(marked.text(), None);
        marked.press((1, 1), 3, None);
        marked.drag((0, 0), 6);
        assert_eq!(marked.text().as_deref(), Some("one\nthen this\nand"));
    }

    #[test]
    fn a_double_press_takes_the_word_and_a_single_one_selects_nothing() {
        let mut marked = painted();
        marked.press((1, 0), 6, None);
        assert_eq!(marked.text(), None);
        marked.press((1, 0), 6, Some(word("then this", 6)));
        assert_eq!(marked.text().as_deref(), Some("this"));
        assert_eq!(word("año nuevo", 2), 0..4);
    }
}
