//! A minimal multi-line editor over [`Buffer`]. The text rules live in the core; this file only
//! connects them to GPUI: keys, mouse, IME, clipboard and painting.
//!
//! Limits: plain text (no highlighting while editing), no wrapping and no line numbers.
use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, Element, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, InspectorElementId,
    IntoElement, KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PaintQuad, Pixels, Point, Render, ScrollHandle, ShapedLine, SharedString, Style, TextRun,
    UTF16Selection, UnderlineStyle, Window, actions, div, fill, point, prelude::*, px, relative,
    rgba, size,
};
use proofview_core::domain::buffer::Buffer;

use super::style::WHITE;

actions!(
    proofview_editor,
    [
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        Home,
        End,
        SelectHome,
        SelectEnd,
        SelectAll,
        Backspace,
        Delete,
        Enter,
        Tab,
        Undo,
        Redo,
        Copy,
        Cut,
        Paste,
    ]
);

const CONTEXT: &str = "ProofviewEditor";
const TAB: &str = "    ";

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("left", Left, Some(CONTEXT)),
        KeyBinding::new("right", Right, Some(CONTEXT)),
        KeyBinding::new("up", Up, Some(CONTEXT)),
        KeyBinding::new("down", Down, Some(CONTEXT)),
        KeyBinding::new("shift-left", SelectLeft, Some(CONTEXT)),
        KeyBinding::new("shift-right", SelectRight, Some(CONTEXT)),
        KeyBinding::new("shift-up", SelectUp, Some(CONTEXT)),
        KeyBinding::new("shift-down", SelectDown, Some(CONTEXT)),
        KeyBinding::new("home", Home, Some(CONTEXT)),
        KeyBinding::new("end", End, Some(CONTEXT)),
        KeyBinding::new("shift-home", SelectHome, Some(CONTEXT)),
        KeyBinding::new("shift-end", SelectEnd, Some(CONTEXT)),
        KeyBinding::new("ctrl-a", SelectAll, Some(CONTEXT)),
        KeyBinding::new("backspace", Backspace, Some(CONTEXT)),
        KeyBinding::new("delete", Delete, Some(CONTEXT)),
        KeyBinding::new("enter", Enter, Some(CONTEXT)),
        KeyBinding::new("tab", Tab, Some(CONTEXT)),
        KeyBinding::new("ctrl-z", Undo, Some(CONTEXT)),
        KeyBinding::new("ctrl-shift-z", Redo, Some(CONTEXT)),
        KeyBinding::new("ctrl-y", Redo, Some(CONTEXT)),
        KeyBinding::new("ctrl-c", Copy, Some(CONTEXT)),
        KeyBinding::new("ctrl-x", Cut, Some(CONTEXT)),
        KeyBinding::new("ctrl-v", Paste, Some(CONTEXT)),
        KeyBinding::new("cmd-a", SelectAll, Some(CONTEXT)),
        KeyBinding::new("cmd-z", Undo, Some(CONTEXT)),
        KeyBinding::new("cmd-shift-z", Redo, Some(CONTEXT)),
        KeyBinding::new("cmd-c", Copy, Some(CONTEXT)),
        KeyBinding::new("cmd-x", Cut, Some(CONTEXT)),
        KeyBinding::new("cmd-v", Paste, Some(CONTEXT)),
    ]);
}

/// What the last paint measured, for mouse hit-testing and the IME.
#[derive(Default)]
struct Laid {
    lines: Vec<ShapedLine>,
    /// Byte offset where each prepared line starts.
    starts: Vec<usize>,
    /// Row of `lines[0]`: only rows near the viewport are shaped.
    first_row: usize,
    bounds: Option<Bounds<Pixels>>,
    line_height: Pixels,
}

/// Emitted when something the parent view shows changed: the line count or the draft flag.
/// Cursor, selection and scroll changes stay inside the editor.
pub struct SummaryChanged;

impl EventEmitter<SummaryChanged> for Editor {}

pub struct Editor {
    shown: (usize, bool),
    buffer: Buffer,
    focus: FocusHandle,
    scroll: ScrollHandle,
    marked: Option<Range<usize>>,
    laid: Laid,
    selecting: bool,
}

impl Editor {
    pub fn new(text: String, cx: &mut Context<Self>) -> Self {
        let buffer = Buffer::new(text);
        Self {
            shown: (buffer.line_count(), buffer.modified()),
            buffer,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            marked: None,
            laid: Laid::default(),
            selecting: false,
        }
    }

    pub fn modified(&self) -> bool {
        self.buffer.modified()
    }

    pub fn text(&self) -> &str {
        self.buffer.text()
    }

    pub fn persisted(&self) -> &str {
        self.buffer.persisted()
    }

    pub fn mark_persisted(&mut self, written: String, cx: &mut Context<Self>) {
        self.buffer.mark_persisted(written);
        self.changed(cx);
    }

    pub fn line_count(&self) -> usize {
        self.buffer.line_count()
    }

    /// Runs `edit`, then keeps the cursor on screen and repaints.
    fn apply(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Buffer)) {
        edit(&mut self.buffer);
        self.marked = None;
        self.reveal_cursor();
        self.changed(cx);
    }

    /// Repaints the editor and tells the parent only when what it shows changed.
    fn changed(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let summary = (self.buffer.line_count(), self.buffer.modified());
        if summary != self.shown {
            self.shown = summary;
            cx.emit(SummaryChanged);
        }
    }

    fn reveal_cursor(&mut self) {
        let height = self.laid.line_height;
        if height <= px(0.) {
            return;
        }
        let (line, _) = self.buffer.line_col();
        let top = height * line as f32;
        let view = self.scroll.bounds().size.height;
        let shown = -self.scroll.offset().y;
        let y = if top < shown {
            top
        } else if top + height > shown + view {
            top + height - view
        } else {
            return;
        };
        self.scroll.set_offset(point(self.scroll.offset().x, -y));
    }

    fn offset_at(&self, position: Point<Pixels>) -> usize {
        let (Some(bounds), true) = (self.laid.bounds, !self.laid.lines.is_empty()) else {
            return 0;
        };
        let row = ((position.y - bounds.top()) / self.laid.line_height).floor();
        let last = self.laid.first_row + self.laid.lines.len() - 1;
        let row = (row.max(0.) as usize).clamp(self.laid.first_row, last) - self.laid.first_row;
        let within = self.laid.lines[row].closest_index_for_x(position.x - bounds.left());
        self.laid.starts[row] + within
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus);
        self.selecting = true;
        let at = self.offset_at(event.position);
        if event.modifiers.shift {
            self.apply(cx, |b| b.select_to(at));
        } else {
            self.apply(cx, |b| b.set_cursor(at));
        }
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            let at = self.offset_at(event.position);
            self.apply(cx, |b| b.select_to(at));
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }

    fn selected_text(&self) -> Option<String> {
        let range = self.buffer.selection();
        (!range.is_empty()).then(|| self.buffer.text()[range].to_string())
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let (mut bytes, mut units) = (0, 0);
        for ch in self.buffer.text().chars() {
            if units >= offset {
                break;
            }
            units += ch.len_utf16();
            bytes += ch.len_utf8();
        }
        bytes
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let (mut bytes, mut units) = (0, 0);
        for ch in self.buffer.text().chars() {
            if bytes >= offset {
                break;
            }
            bytes += ch.len_utf8();
            units += ch.len_utf16();
        }
        units
    }

    fn range_from_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(r.start)..self.offset_from_utf16(r.end)
    }

    fn range_to_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(r.start)..self.offset_to_utf16(r.end)
    }
}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual.replace(self.range_to_utf16(&range));
        Some(self.buffer.text()[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.buffer.selection()),
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.range_to_utf16(r))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .map(|r| self.range_from_utf16(&r))
            .or(self.marked.clone())
            .unwrap_or_else(|| self.buffer.selection());
        self.apply(cx, |b| {
            b.select(range);
            b.insert(text);
        });
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        selected_utf16: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .map(|r| self.range_from_utf16(&r))
            .or(self.marked.clone())
            .unwrap_or_else(|| self.buffer.selection());
        let start = range.start;
        self.apply(cx, |b| {
            b.select(range);
            b.insert(text);
        });
        if !text.is_empty() {
            self.marked = Some(start..start + text.len());
        }
        if let Some(sel) = selected_utf16 {
            // Relative to the inserted text; convert inside it.
            let inserted = text;
            let to_bytes = |units: usize| {
                let (mut bytes, mut seen) = (0, 0);
                for ch in inserted.chars() {
                    if seen >= units {
                        break;
                    }
                    seen += ch.len_utf16();
                    bytes += ch.len_utf8();
                }
                bytes
            };
            let (a, b) = (start + to_bytes(sel.start), start + to_bytes(sel.end));
            self.buffer.select(a..b);
        }
        self.changed(cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range_utf16);
        let absolute = self.buffer.line_of(range.start);
        let row = absolute.checked_sub(self.laid.first_row)?;
        let line = self.laid.lines.get(row)?;
        let (from, to) = (
            line.x_for_index(range.start - self.laid.starts[row]),
            line.x_for_index((range.end - self.laid.starts[row]).min(line.len())),
        );
        let top = bounds.top() + self.laid.line_height * absolute as f32;
        Some(Bounds::new(
            point(bounds.left() + from, top),
            size(to - from, self.laid.line_height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        self.laid.bounds?;
        Some(self.offset_to_utf16(self.offset_at(position)))
    }
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.entity();
        div()
            .id("editor")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|e, _: &Left, _, cx| e.apply(cx, |b| b.move_left(false))))
            .on_action(cx.listener(|e, _: &Right, _, cx| e.apply(cx, |b| b.move_right(false))))
            .on_action(cx.listener(|e, _: &Up, _, cx| e.apply(cx, |b| b.move_up(false))))
            .on_action(cx.listener(|e, _: &Down, _, cx| e.apply(cx, |b| b.move_down(false))))
            .on_action(cx.listener(|e, _: &SelectLeft, _, cx| e.apply(cx, |b| b.move_left(true))))
            .on_action(cx.listener(|e, _: &SelectRight, _, cx| e.apply(cx, |b| b.move_right(true))))
            .on_action(cx.listener(|e, _: &SelectUp, _, cx| e.apply(cx, |b| b.move_up(true))))
            .on_action(cx.listener(|e, _: &SelectDown, _, cx| e.apply(cx, |b| b.move_down(true))))
            .on_action(cx.listener(|e, _: &Home, _, cx| e.apply(cx, |b| b.move_home(false))))
            .on_action(cx.listener(|e, _: &End, _, cx| e.apply(cx, |b| b.move_end(false))))
            .on_action(cx.listener(|e, _: &SelectHome, _, cx| e.apply(cx, |b| b.move_home(true))))
            .on_action(cx.listener(|e, _: &SelectEnd, _, cx| e.apply(cx, |b| b.move_end(true))))
            .on_action(cx.listener(|e, _: &SelectAll, _, cx| e.apply(cx, Buffer::select_all)))
            .on_action(cx.listener(|e, _: &Backspace, _, cx| e.apply(cx, Buffer::delete_backward)))
            .on_action(cx.listener(|e, _: &Delete, _, cx| e.apply(cx, Buffer::delete_forward)))
            .on_action(cx.listener(|e, _: &Enter, _, cx| e.apply(cx, |b| b.insert("\n"))))
            .on_action(cx.listener(|e, _: &Tab, _, cx| e.apply(cx, |b| b.insert(TAB))))
            .on_action(cx.listener(|e, _: &Undo, _, cx| {
                e.apply(cx, |b| {
                    b.undo();
                })
            }))
            .on_action(cx.listener(|e, _: &Redo, _, cx| {
                e.apply(cx, |b| {
                    b.redo();
                })
            }))
            .on_action(cx.listener(|e, _: &Copy, _, cx| {
                if let Some(text) = e.selected_text() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
            }))
            .on_action(cx.listener(|e, _: &Cut, _, cx| {
                if let Some(text) = e.selected_text() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    e.apply(cx, Buffer::delete_backward);
                }
            }))
            .on_action(cx.listener(|e, _: &Paste, _, cx| {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    e.apply(cx, |b| b.insert(&text.replace("\r\n", "\n")));
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(EditorElement { editor: me })
    }
}

/// Rows shaped beyond each edge of the viewport, so small scrolls reveal prepared text.
const ROW_MARGIN: usize = 4;

/// Rows to prepare for a viewport `top..bottom` (relative to the first row's top), plus
/// `margin` rows on both sides. Always inside `0..total`; empty only when `total` is 0.
fn visible_rows(
    top: f32,
    bottom: f32,
    line_height: f32,
    total: usize,
    margin: usize,
) -> Range<usize> {
    if total == 0 || line_height <= 0. {
        return 0..0;
    }
    let last = total - 1;
    let first = ((top.max(0.) / line_height).floor() as usize).min(last);
    let end = ((bottom.max(0.) / line_height).ceil() as usize).min(total);
    let end = end.max(first + 1);
    first.saturating_sub(margin)..(end + margin).min(total)
}

struct EditorElement {
    editor: Entity<Editor>,
}

struct Prepaint {
    lines: Vec<ShapedLine>,
    starts: Vec<usize>,
    first_row: usize,
    selection: Vec<PaintQuad>,
    cursor: Option<PaintQuad>,
    line_height: Pixels,
}

impl IntoElement for EditorElement {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let rows = self.editor.read(cx).buffer.line_count();
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = (window.line_height() * rows as f32).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Prepaint {
        let editor = self.editor.read(cx);
        let text = editor.buffer.text();
        let selection = editor.buffer.selection();
        let cursor = editor.buffer.cursor();
        let marked = editor.marked.clone();
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();

        let rows = visible_rows(
            f32::from(window.content_mask().bounds.top() - bounds.top()),
            f32::from(window.content_mask().bounds.bottom() - bounds.top()),
            f32::from(line_height),
            editor.buffer.line_count(),
            ROW_MARGIN,
        );
        let first_row = rows.start;
        let (mut lines, mut starts) = (Vec::new(), Vec::new());
        for row in rows {
            let range = editor.buffer.line_range(row);
            let (start, end) = (range.start, range.end);
            let line = &text[range];
            let run = TextRun {
                len: line.len(),
                font: style.font(),
                color: style.color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let runs = match marked.as_ref().filter(|m| m.start < end && m.end > start) {
                Some(m) => {
                    let (from, to) = (m.start.max(start) - start, m.end.min(end) - start);
                    [
                        TextRun {
                            len: from,
                            ..run.clone()
                        },
                        TextRun {
                            len: to - from,
                            underline: Some(UnderlineStyle {
                                color: Some(run.color),
                                thickness: px(1.),
                                wavy: false,
                            }),
                            ..run.clone()
                        },
                        TextRun {
                            len: line.len() - to,
                            ..run
                        },
                    ]
                    .into_iter()
                    .filter(|r| r.len > 0)
                    .collect()
                }
                None if line.is_empty() => Vec::new(),
                None => vec![run],
            };
            lines.push(window.text_system().shape_line(
                SharedString::from(line.to_string()),
                font_size,
                &runs,
                None,
            ));
            starts.push(start);
        }

        let mut quads = Vec::new();
        let mut caret = None;
        for (row, (line, &start)) in lines.iter().zip(&starts).enumerate() {
            let end = start + line.len();
            let top = bounds.top() + line_height * (first_row + row) as f32;
            if selection.start <= end && selection.end >= start {
                let (lo, hi) = (selection.start.max(start), selection.end.min(end));
                let spans_break = selection.end > end;
                if hi > lo || spans_break {
                    let right =
                        line.x_for_index(hi - start) + if spans_break { px(6.) } else { px(0.) };
                    quads.push(fill(
                        Bounds::new(
                            point(bounds.left() + line.x_for_index(lo - start), top),
                            size(right - line.x_for_index(lo - start), line_height),
                        ),
                        rgba(0x3b82f640),
                    ));
                }
            }
            if selection.is_empty() && cursor >= start && cursor <= end {
                caret = Some(fill(
                    Bounds::new(
                        point(bounds.left() + line.x_for_index(cursor - start), top),
                        size(px(2.), line_height),
                    ),
                    gpui::rgb(WHITE),
                ));
            }
        }
        Prepaint {
            lines,
            starts,
            first_row,
            selection: quads,
            cursor: caret,
            line_height,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepaint: &mut Prepaint,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.editor.read(cx).focus.clone();
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.editor.clone()),
            cx,
        );
        for quad in prepaint.selection.drain(..) {
            window.paint_quad(quad);
        }
        for (row, line) in prepaint.lines.iter().enumerate() {
            let origin = point(
                bounds.left(),
                bounds.top() + prepaint.line_height * (prepaint.first_row + row) as f32,
            );
            line.paint(origin, prepaint.line_height, window, cx).ok();
        }
        if focus.is_focused(window)
            && let Some(caret) = prepaint.cursor.take()
        {
            window.paint_quad(caret);
        }
        let laid = Laid {
            lines: std::mem::take(&mut prepaint.lines),
            starts: std::mem::take(&mut prepaint.starts),
            first_row: prepaint.first_row,
            bounds: Some(bounds),
            line_height: prepaint.line_height,
        };
        self.editor.update(cx, |editor, _| editor.laid = laid);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_rows_near_the_viewport_are_prepared() {
        use super::visible_rows;
        // 20px rows, a 100px viewport scrolled to row 50 of 10,000.
        assert_eq!(visible_rows(1000., 1100., 20., 10_000, 4), 46..59);
        // Top of the file: the margin never goes below row 0.
        assert_eq!(visible_rows(0., 100., 20., 10_000, 4), 0..9);
        // Bottom of the file: the last row is included, nothing past it.
        assert_eq!(
            visible_rows(199_900., 200_000., 20., 10_000, 4),
            9_991..10_000
        );
        // Short files and a scrolled-away viewport still yield a valid, nonempty range.
        assert_eq!(visible_rows(0., 100., 20., 3, 4), 0..3);
        assert_eq!(visible_rows(9_000., 9_100., 20., 3, 0), 2..3);
        assert_eq!(visible_rows(0., 100., 20., 0, 4), 0..0);
    }

    use std::{cell::Cell, cell::RefCell, rc::Rc};

    use gpui::Application;

    use super::*;

    #[test]
    fn only_a_change_the_parent_shows_is_emitted() {
        let events = Rc::new(Cell::new(0));
        let seen = Rc::new(RefCell::new(Vec::new()));
        let (counted, record) = (events.clone(), seen.clone());
        Application::headless().run(move |cx| {
            let editor = cx.new(|cx| Editor::new("a\nb".into(), cx));
            cx.subscribe(&editor, move |_, _: &SummaryChanged, _| {
                counted.set(counted.get() + 1)
            })
            .detach();
            let steps: [fn(&mut Buffer); 6] = [
                |b| b.move_down(false),
                |b| b.select_all(),
                |b| b.insert("x"),
                |b| b.insert("y"),
                |b| b.insert("\n"),
                |b| _ = b.undo(),
            ];
            for edit in steps {
                editor.update(cx, |e, cx| e.apply(cx, edit));
                record.borrow_mut().push(events.get());
            }
            editor.update(cx, |e, cx| e.mark_persisted(e.text().to_string(), cx));
            record.borrow_mut().push(events.get());
            // Quitting needs a turn of the loop, like the workspace regression test.
            cx.spawn(async move |cx| {
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
        // cursor move, selection, becomes modified, same summary, new line, line removed, saved
        assert_eq!(*seen.borrow(), [0, 0, 1, 1, 2, 3, 4]);
    }
}
