//! A minimal multi-line editor over [`Buffer`]. The text rules live in the core; this file only
//! connects them to GPUI: keys, mouse, IME, clipboard and painting.
//!
//! It paints a gutter (line numbers and contract marks) beside the text, and the syntax colors
//! the parent hands over. Limits: no wrapping.
use std::{
    borrow::Cow,
    collections::{HashMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    ops::Range,
};

use super::scrollbar;
use gpui::{
    App, Bounds, ClipboardItem, Context, Element, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, HighlightStyle,
    InspectorElementId, IntoElement, KeyBinding, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, Render, ScrollHandle, ShapedLine,
    SharedString, Style, TextRun, UTF16Selection, UnderlineStyle, Window, actions, div, fill,
    point, prelude::*, px, relative, rgba, size,
};
use proofview_core::domain::{buffer::Buffer, highlight::LineSpans};

use super::style::{Highlights, MUTED, SELECTED, WHITE, line_highlights};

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
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        DeleteWordBackward,
        DeleteWordForward,
        MoveLinesUp,
        MoveLinesDown,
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
        KeyBinding::new("ctrl-left", WordLeft, Some(CONTEXT)),
        KeyBinding::new("ctrl-right", WordRight, Some(CONTEXT)),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, Some(CONTEXT)),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, Some(CONTEXT)),
        KeyBinding::new("ctrl-backspace", DeleteWordBackward, Some(CONTEXT)),
        KeyBinding::new("ctrl-delete", DeleteWordForward, Some(CONTEXT)),
        KeyBinding::new("alt-up", MoveLinesUp, Some(CONTEXT)),
        KeyBinding::new("alt-down", MoveLinesDown, Some(CONTEXT)),
        KeyBinding::new("cmd-a", SelectAll, Some(CONTEXT)),
        KeyBinding::new("cmd-z", Undo, Some(CONTEXT)),
        KeyBinding::new("cmd-shift-z", Redo, Some(CONTEXT)),
        KeyBinding::new("cmd-c", Copy, Some(CONTEXT)),
        KeyBinding::new("cmd-x", Cut, Some(CONTEXT)),
        KeyBinding::new("cmd-v", Paste, Some(CONTEXT)),
    ]);
}

/// Height of a row when nothing has been painted yet; the pane sets 23px.
const FALLBACK_LINE_HEIGHT: f32 = 23.;
/// Width of the number column minus its digits, then per digit, then the marker column.
const NUMBER_BASE: f32 = 18.;
const DIGIT: f32 = 8.;
const MARKER_COLUMN: f32 = 24.;
/// Space between the gutter and the text.
const TEXT_GAP: f32 = 8.;

/// Total width of the gutter for a file of `lines` lines.
fn gutter_width(lines: usize) -> f32 {
    number_column(lines) + MARKER_COLUMN
}

fn number_column(lines: usize) -> f32 {
    NUMBER_BASE + lines.to_string().len().max(2) as f32 * DIGIT
}

/// What the gutter shows for one line: the contract state of the function starting there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub glyph: &'static str,
    pub color: u32,
    /// The function is the selected one: its row is highlighted.
    pub active: bool,
    /// Index of the function that starts on this line; pressing the gutter selects it.
    pub function: Option<usize>,
}

/// Syntax colors for one text. They are only trusted for the rows that still read the same.
pub struct Colors {
    text: String,
    /// Highlights of each line, relative to the start of that line.
    lines: Vec<Highlights>,
    /// Byte range of each line of `text`.
    ranges: Vec<Range<usize>>,
    /// First row of `text` holding each distinct line, by hash of the line.
    first_row_of: HashMap<u64, usize>,
}

/// How the lines of the buffer now line up with the lines the colors were computed for:
/// the rows that kept their text at the top and at the bottom of the file. The rows between
/// them were edited, inserted, removed or moved.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Align {
    prefix: usize,
    suffix: usize,
    old_len: usize,
    new_len: usize,
}

impl Colors {
    pub fn new(text: String, spans: &[LineSpans]) -> Self {
        let mut ranges = Vec::new();
        let mut start = 0;
        for piece in text.split('\n') {
            ranges.push(start..start + piece.len());
            start += piece.len() + 1;
        }
        let mut first_row_of = HashMap::new();
        for (row, range) in ranges.iter().enumerate() {
            first_row_of
                .entry(hash_of(&text[range.clone()]))
                .or_insert(row);
        }
        Self {
            lines: spans.iter().map(line_highlights).collect(),
            ranges,
            first_row_of,
            text,
        }
    }

    fn old_line(&self, row: usize) -> Option<&str> {
        self.text.get(self.ranges.get(row)?.clone())
    }

    /// Compares the buffer with the colored text, line by line from both ends.
    fn align(&self, buffer: &Buffer) -> Align {
        let (old_len, new_len) = (self.ranges.len(), buffer.line_count());
        let new = |row: usize| &buffer.text()[buffer.line_range(row)];
        let max = old_len.min(new_len);
        let mut prefix = 0;
        while prefix < max && self.old_line(prefix) == Some(new(prefix)) {
            prefix += 1;
        }
        let mut suffix = 0;
        while suffix < max - prefix
            && self.old_line(old_len - 1 - suffix) == Some(new(new_len - 1 - suffix))
        {
            suffix += 1;
        }
        Align {
            prefix,
            suffix,
            old_len,
            new_len,
        }
    }

    /// The highlights to show for `row`, whose current text is `line`, so that an edit does
    /// not blank colors that are still right until the next recolor:
    /// - a row that kept its text at the top or bottom of the file keeps its colors;
    /// - a line that reads like one of the colored lines (a moved line, a copy) takes theirs;
    /// - an edited line keeps the colors of its unchanged beginning and end, shifted.
    ///
    /// Anything else is plain until the recolor arrives.
    fn row(&self, align: &Align, row: usize, line: &str) -> Option<Cow<'_, Highlights>> {
        let kept = if row < align.prefix {
            Some(row)
        } else if row + align.suffix >= align.new_len {
            (row + align.old_len).checked_sub(align.new_len)
        } else {
            None
        };
        if let Some(old) = kept {
            return self.lines.get(old).map(Cow::Borrowed);
        }
        if let Some(&old) = self.first_row_of.get(&hash_of(line))
            && self.old_line(old) == Some(line)
        {
            return self.lines.get(old).map(Cow::Borrowed);
        }
        // Inside the edited block the same row usually is the same line, changed.
        if row + align.suffix >= align.old_len {
            return None;
        }
        let old = row;
        let before = self.old_line(old)?;
        self.edited_row(self.lines.get(old)?, before, line)
            .map(Cow::Owned)
    }

    /// `old`'s highlights for the text it shares with `line` at the start and at the end.
    fn edited_row(&self, old: &Highlights, before: &str, line: &str) -> Option<Highlights> {
        let head = before
            .chars()
            .zip(line.chars())
            .take_while(|(a, b)| a == b)
            .map(|(c, _)| c.len_utf8())
            .sum::<usize>();
        let room = before.len().min(line.len()) - head;
        let tail = before
            .chars()
            .rev()
            .zip(line.chars().rev())
            .take_while(|(a, b)| a == b)
            .map(|(c, _)| c.len_utf8())
            .sum::<usize>()
            .min(room);
        let tail = (0..=tail)
            .rev()
            .find(|&n| {
                before.is_char_boundary(before.len() - n) && line.is_char_boundary(line.len() - n)
            })
            .unwrap_or(0);
        let (old_tail, shift) = (
            before.len() - tail,
            line.len() as isize - before.len() as isize,
        );
        let mut out = Vec::new();
        for (range, style) in old {
            if range.start < head {
                out.push((range.start..range.end.min(head), *style));
            }
            if tail > 0 && range.end > old_tail {
                let start = range.start.max(old_tail).saturating_add_signed(shift);
                let end = range.end.saturating_add_signed(shift);
                out.push((start..end, *style));
            }
        }
        (!out.is_empty()).then_some(out)
    }
}

/// One `TextRun` per styled or unstyled piece of `line`. A highlight that is out of order,
/// empty, past the end or off a character boundary is skipped, so the runs always cover the
/// whole line exactly once.
fn styled_runs(line: &str, highlights: &Highlights, base: &TextRun) -> Vec<TextRun> {
    let piece = |len: usize, style: Option<&HighlightStyle>| {
        let mut run = TextRun {
            len,
            ..base.clone()
        };
        if let Some(style) = style {
            if let Some(color) = style.color {
                run.color = color;
            }
            if let Some(weight) = style.font_weight {
                run.font.weight = weight;
            }
            if let Some(italic) = style.font_style {
                run.font.style = italic;
            }
        }
        run
    };
    let mut runs = Vec::new();
    let mut at = 0;
    for (range, style) in highlights {
        let end = range.end.min(line.len());
        let valid = range.start >= at
            && range.start < end
            && line.is_char_boundary(range.start)
            && line.is_char_boundary(end);
        if !valid {
            continue;
        }
        if range.start > at {
            runs.push(piece(range.start - at, None));
        }
        runs.push(piece(end - range.start, Some(style)));
        at = end;
    }
    if at < line.len() {
        runs.push(piece(line.len() - at, None));
    }
    runs
}

fn hash_of(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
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

/// Emitted when the text itself changed (not the cursor): the colors need recomputing.
pub struct TextChanged;

impl EventEmitter<TextChanged> for Editor {}

/// Emitted when the gutter is pressed on a row that has a function; carries the row.
pub struct LineClicked(pub usize);

impl EventEmitter<LineClicked> for Editor {}

pub struct Editor {
    shown: (usize, bool),
    text_hash: u64,
    buffer: Buffer,
    focus: FocusHandle,
    scroll: ScrollHandle,
    marked: Option<Range<usize>>,
    laid: Laid,
    selecting: bool,
    single_line: bool,
    colors: Option<Colors>,
    /// How the buffer lines up with `colors`; recomputed whenever either changes.
    align: Align,
    /// Set by the parent on every frame; one entry per line while it applies.
    marks: Vec<Option<Mark>>,
    /// Whether syntax colors are on (key `c`).
    colored: bool,
    /// Where the gutter was last painted, for presses.
    gutter: Option<Bounds<Pixels>>,
}

impl Editor {
    pub fn new(text: String, cx: &mut Context<Self>) -> Self {
        let buffer = Buffer::new(text);
        Self {
            shown: (buffer.line_count(), buffer.modified()),
            text_hash: hash_of(buffer.text()),
            buffer,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            marked: None,
            laid: Laid::default(),
            selecting: false,
            single_line: false,
            colors: None,
            align: Align::default(),
            marks: Vec::new(),
            colored: true,
            gutter: None,
        }
    }

    /// Colors for the text; rows whose text no longer matches stay plain.
    pub fn set_colors(&mut self, colors: Colors, cx: &mut Context<Self>) {
        self.align = colors.align(&self.buffer);
        self.colors = Some(colors);
        cx.notify();
    }

    /// What the parent shows next to the text. It does not repaint: the parent calls this
    /// while it renders, just before the editor does.
    pub fn set_view(&mut self, marks: Vec<Option<Mark>>, colored: bool) {
        self.marks = marks;
        self.colored = colored;
    }

    /// Puts the saved text back, dropping every edit and the undo history.
    pub fn discard(&mut self, cx: &mut Context<Self>) {
        self.buffer = Buffer::new(self.buffer.persisted().to_string());
        self.marked = None;
        self.changed(cx);
    }

    pub fn search_input(cx: &mut Context<Self>) -> Self {
        Self {
            single_line: true,
            ..Self::new(String::new(), cx)
        }
    }

    pub fn clear_query(&mut self, cx: &mut Context<Self>) {
        debug_assert!(self.single_line);
        self.buffer = Buffer::new("");
        self.marked = None;
        self.changed(cx);
    }

    /// The selected bytes; empty when there is only a cursor.
    pub fn selection(&self) -> std::ops::Range<usize> {
        self.buffer.selection()
    }

    /// Selects `range` and brings it on screen.
    pub fn select_range(&mut self, range: std::ops::Range<usize>, cx: &mut Context<Self>) {
        self.apply(cx, |b| b.select(range));
    }

    pub fn has_selection(&self) -> bool {
        !self.buffer.selection().is_empty() || self.marked.is_some()
    }

    pub fn deselect(&mut self, cx: &mut Context<Self>) {
        self.selecting = false;
        self.apply(cx, |b| b.set_cursor(b.cursor()));
    }

    /// Types `text` at the cursor, as the keyboard would.
    pub fn type_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.apply(cx, |b| b.insert(text));
    }

    pub fn go_to(&mut self, row: usize, cx: &mut Context<Self>) {
        let row = row.min(self.line_count() - 1);
        self.apply(cx, |b| b.select(b.line_range(row)));
        self.scroll_to_line(row, cx);
    }

    /// Scrolls so `row` sits a few rows below the top edge.
    pub fn scroll_to_line(&mut self, row: usize, cx: &mut Context<Self>) {
        let height = if self.laid.line_height > px(0.) {
            self.laid.line_height
        } else {
            px(FALLBACK_LINE_HEIGHT)
        };
        let top = height * row.saturating_sub(4) as f32;
        self.scroll.set_offset(point(self.scroll.offset().x, -top));
        cx.notify();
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
        let hash = hash_of(self.buffer.text());
        if hash != self.text_hash {
            self.text_hash = hash;
            if let Some(colors) = &self.colors {
                self.align = colors.align(&self.buffer);
            }
            cx.emit(TextChanged);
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

    /// Whether `position` lies on a character, not on blank space or past a line's end.
    fn over_text(&self, position: Point<Pixels>) -> bool {
        let Some(bounds) = self.laid.bounds else {
            return false;
        };
        let row = ((position.y - bounds.top()) / self.laid.line_height).floor();
        if row < self.laid.first_row as f32 {
            return false;
        }
        let Some(line) = self.laid.lines.get(row as usize - self.laid.first_row) else {
            return false;
        };
        line.index_for_x(position.x - bounds.left())
            .and_then(|i| line.text.get(i..)?.chars().next())
            .is_some_and(|c| !c.is_whitespace())
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(gutter) = self.gutter.filter(|g| g.contains(&event.position)) {
            let height = if self.laid.line_height > px(0.) {
                self.laid.line_height
            } else {
                px(FALLBACK_LINE_HEIGHT)
            };
            let row = ((event.position.y - gutter.top()) / height).floor().max(0.) as usize;
            if self
                .marks
                .get(row)
                .and_then(Option::as_ref)
                .is_some_and(|m| m.function.is_some())
            {
                cx.emit(LineClicked(row));
            }
            return;
        }
        window.focus(&self.focus);
        // Repeated clicks keep what they selected: the pointer must not redraw it while
        // still pressed.
        let repeated = event.click_count > 1 && !event.modifiers.shift;
        self.selecting = !repeated;
        let at = self.offset_at(event.position);
        if event.modifiers.shift {
            self.apply(cx, |b| b.select_to(at));
        } else if repeated {
            let on_text = self.over_text(event.position);
            self.apply(cx, |b| b.select_click(at, event.click_count, on_text));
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
        let text = if self.single_line {
            text.lines().next().unwrap_or("")
        } else {
            text
        };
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
        let text = if self.single_line {
            text.lines().next().unwrap_or("")
        } else {
            text
        };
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
        let bar = (!self.single_line).then(|| {
            scrollbar::scrollbar("editor-bar", scrollbar::Scrolled::Area(self.scroll.clone()))
        });
        let content = div()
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
            .on_action(
                cx.listener(|e, _: &WordLeft, _, cx| e.apply(cx, |b| b.move_word_left(false))),
            )
            .on_action(
                cx.listener(|e, _: &WordRight, _, cx| e.apply(cx, |b| b.move_word_right(false))),
            )
            .on_action(
                cx.listener(|e, _: &SelectWordLeft, _, cx| e.apply(cx, |b| b.move_word_left(true))),
            )
            .on_action(
                cx.listener(|e, _: &SelectWordRight, _, cx| {
                    e.apply(cx, |b| b.move_word_right(true))
                }),
            )
            .on_action(cx.listener(|e, _: &DeleteWordBackward, _, cx| {
                e.apply(cx, Buffer::delete_word_backward)
            }))
            .on_action(cx.listener(|e, _: &DeleteWordForward, _, cx| {
                e.apply(cx, Buffer::delete_word_forward)
            }))
            .on_action(cx.listener(|e, _: &MoveLinesUp, _, cx| e.apply(cx, |b| b.move_lines(true))))
            .on_action(
                cx.listener(|e, _: &MoveLinesDown, _, cx| e.apply(cx, |b| b.move_lines(false))),
            )
            .on_action(cx.listener(|e, _: &Home, _, cx| e.apply(cx, |b| b.move_home(false))))
            .on_action(cx.listener(|e, _: &End, _, cx| e.apply(cx, |b| b.move_end(false))))
            .on_action(cx.listener(|e, _: &SelectHome, _, cx| e.apply(cx, |b| b.move_home(true))))
            .on_action(cx.listener(|e, _: &SelectEnd, _, cx| e.apply(cx, |b| b.move_end(true))))
            .on_action(cx.listener(|e, _: &SelectAll, _, cx| e.apply(cx, Buffer::select_all)))
            .on_action(cx.listener(|e, _: &Backspace, _, cx| e.apply(cx, Buffer::delete_backward)))
            .on_action(cx.listener(|e, _: &Delete, _, cx| e.apply(cx, Buffer::delete_forward)))
            .on_action(cx.listener(|e, _: &Enter, _, cx| {
                if !e.single_line {
                    e.apply(cx, |b| b.insert("\n"))
                }
            }))
            .on_action(cx.listener(|e, _: &Tab, _, cx| {
                if !e.single_line {
                    e.apply(cx, |b| b.insert(TAB))
                }
            }))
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
                    if e.single_line {
                        e.type_text(text.lines().next().unwrap_or(""), cx);
                    } else {
                        e.type_text(&text.replace("\r\n", "\n"), cx);
                    }
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .w_full()
                    .when(!self.single_line, |el| {
                        el.child(GutterElement { editor: me.clone() })
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .when(!self.single_line, |el| el.pl(px(TEXT_GAP)))
                            .child(EditorElement { editor: me }),
                    ),
            );
        div().relative().size_full().child(content).children(bar)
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
    shift: Pixels,
    backgrounds: Vec<PaintQuad>,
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
            let colored = editor
                .colors
                .as_ref()
                .filter(|_| editor.colored)
                .and_then(|colors| colors.row(&editor.align, row, line));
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
                None => match colored {
                    Some(highlights) => styled_runs(line, &highlights, &run),
                    None => vec![run],
                },
            };
            lines.push(window.text_system().shape_line(
                SharedString::from(line.to_string()),
                font_size,
                &runs,
                None,
            ));
            starts.push(start);
        }

        // Keep the insertion point visible even in a narrow search field.
        let mut bounds = bounds;
        let shift = if editor.single_line
            && let Some(line) = lines.first()
        {
            (line.x_for_index(cursor) + px(3.) - bounds.size.width).max(px(0.))
        } else {
            px(0.)
        };
        bounds.origin.x -= shift;
        let backgrounds = (first_row..first_row + lines.len())
            .filter(|&row| {
                editor
                    .marks
                    .get(row)
                    .and_then(Option::as_ref)
                    .is_some_and(|m| m.active)
            })
            .map(|row| {
                fill(
                    Bounds::new(
                        point(bounds.left(), bounds.top() + line_height * row as f32),
                        size(bounds.size.width, line_height),
                    ),
                    gpui::rgb(SELECTED),
                )
            })
            .collect();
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
            shift,
            backgrounds,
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
        let mut bounds = bounds;
        bounds.origin.x -= prepaint.shift;
        for quad in prepaint.backgrounds.drain(..) {
            window.paint_quad(quad);
        }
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

/// Line numbers and contract marks, painted for the rows near the viewport.
struct GutterElement {
    editor: Entity<Editor>,
}

struct GutterRow {
    row: usize,
    number: ShapedLine,
    glyph: Option<ShapedLine>,
    active: bool,
}

struct GutterPrepaint {
    rows: Vec<GutterRow>,
    line_height: Pixels,
}

impl IntoElement for GutterElement {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for GutterElement {
    type RequestLayoutState = ();
    type PrepaintState = GutterPrepaint;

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
        style.size.width = px(gutter_width(rows)).into();
        style.size.height = (window.line_height() * rows as f32).into();
        style.flex_shrink = 0.;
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
    ) -> GutterPrepaint {
        let editor = self.editor.read(cx);
        let style = window.text_style();
        let line_height = window.line_height();
        let total = editor.buffer.line_count();
        let rows = visible_rows(
            f32::from(window.content_mask().bounds.top() - bounds.top()),
            f32::from(window.content_mask().bounds.bottom() - bounds.top()),
            f32::from(line_height),
            total,
            ROW_MARGIN,
        );
        let shape = |window: &mut Window, text: &'static str, size: f32, color: u32| {
            window.text_system().shape_line(
                SharedString::from(text),
                px(size),
                &[TextRun {
                    len: text.len(),
                    font: style.font(),
                    color: gpui::rgb(color).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }],
                None,
            )
        };
        let rows = rows
            .map(|row| {
                let mark = editor.marks.get(row).and_then(Option::as_ref);
                let active = mark.is_some_and(|m| m.active);
                let number = SharedString::from((row + 1).to_string());
                let number = window.text_system().shape_line(
                    number.clone(),
                    px(12.),
                    &[TextRun {
                        len: number.len(),
                        font: style.font(),
                        color: gpui::rgb(if active { WHITE } else { MUTED }).into(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    }],
                    None,
                );
                let glyph = mark.map(|m| shape(window, m.glyph, 13., m.color));
                GutterRow {
                    row,
                    number,
                    glyph,
                    active,
                }
            })
            .collect();
        GutterPrepaint { rows, line_height }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepaint: &mut GutterPrepaint,
        window: &mut Window,
        cx: &mut App,
    ) {
        let height = prepaint.line_height;
        let numbers = px(number_column(self.editor.read(cx).buffer.line_count()));
        for line in &prepaint.rows {
            let top = bounds.top() + height * line.row as f32;
            if line.active {
                // The text area starts after a gap; the highlight crosses it.
                window.paint_quad(fill(
                    Bounds::new(
                        point(bounds.left(), top),
                        size(bounds.size.width + px(TEXT_GAP), height),
                    ),
                    gpui::rgb(SELECTED),
                ));
                window.paint_quad(fill(
                    Bounds::new(point(bounds.left(), top), size(px(2.), height)),
                    gpui::rgb(WHITE),
                ));
            }
            let x = bounds.left() + numbers - px(6.) - line.number.width;
            line.number.paint(point(x, top), height, window, cx).ok();
            if let Some(glyph) = &line.glyph {
                let x = bounds.left() + numbers + (px(MARKER_COLUMN) - glyph.width) / 2.;
                glyph.paint(point(x, top), height, window, cx).ok();
            }
        }
        self.editor
            .update(cx, |editor, _| editor.gutter = Some(bounds));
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
    use proofview_core::domain::highlight::Span;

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

    fn base() -> TextRun {
        TextRun {
            len: 0,
            font: gpui::font("mono"),
            color: gpui::rgb(0xd4d4d4).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        }
    }

    fn span(start: usize, end: usize, color: Option<u32>, bold: bool, italic: bool) -> Span {
        Span {
            start,
            end,
            color,
            bold,
            italic,
        }
    }

    /// `(len, color is the span's, bold, italic)` of each run.
    fn shape(runs: &[TextRun]) -> Vec<(usize, bool, bool, bool)> {
        let plain: gpui::Hsla = gpui::rgb(0xd4d4d4).into();
        runs.iter()
            .map(|r| {
                (
                    r.len,
                    r.color != plain,
                    r.font.weight == gpui::FontWeight::BOLD,
                    r.font.style == gpui::FontStyle::Italic,
                )
            })
            .collect()
    }

    #[test]
    fn runs_cover_the_line_with_styled_and_plain_pieces() {
        let line = "fn main() {}";
        let spans = vec![
            span(0, 2, Some(0xff0000), true, false),
            span(3, 7, Some(0x00ff00), false, true),
        ];
        let runs = styled_runs(line, &line_highlights(&spans), &base());
        assert_eq!(
            shape(&runs),
            [
                (2, true, true, false),
                (1, false, false, false),
                (4, true, false, true),
                (5, false, false, false),
            ]
        );
        assert_eq!(runs.iter().map(|r| r.len).sum::<usize>(), line.len());
        // No spans, or none usable: one plain run for the whole line.
        assert_eq!(
            shape(&styled_runs(line, &Vec::new(), &base())),
            [(12, false, false, false)]
        );
        assert!(styled_runs("", &Vec::new(), &base()).is_empty());
    }

    #[test]
    fn highlights_outside_the_line_or_off_a_character_are_skipped() {
        let line = "aé=1";
        let bad = |spans: Vec<Span>| shape(&styled_runs(line, &line_highlights(&spans), &base()));
        // Past the end: clamped to the line.
        assert_eq!(
            bad(vec![span(3, 99, Some(1), false, false)]),
            [(3, false, false, false), (2, true, false, false)]
        );
        // Starting inside `é` (bytes 1..3), or empty, or out of order: ignored.
        assert_eq!(
            bad(vec![span(2, 4, Some(1), false, false)]),
            [(5, false, false, false)]
        );
        assert_eq!(
            bad(vec![span(3, 3, Some(1), false, false)]),
            [(5, false, false, false)]
        );
        assert_eq!(
            bad(vec![
                span(3, 4, Some(1), false, false),
                span(0, 1, Some(2), false, false),
            ]),
            [
                (3, false, false, false),
                (1, true, false, false),
                (1, false, false, false)
            ]
        );
        // Beyond the line entirely.
        assert_eq!(
            bad(vec![span(50, 60, Some(1), false, false)]),
            [(5, false, false, false)]
        );
    }

    fn colored(text: &str) -> Colors {
        // One colored span per line, covering its first byte, tagged by the line's own length.
        let spans = text
            .split('\n')
            .map(|l| {
                if l.is_empty() {
                    Vec::new()
                } else {
                    vec![span(0, l.len().min(2), Some(l.len() as u32), false, false)]
                }
            })
            .collect::<Vec<_>>();
        Colors::new(text.into(), &spans)
    }

    fn shown(colors: &Colors, now: &str) -> Vec<Option<Highlights>> {
        let buffer = Buffer::new(now);
        let align = colors.align(&buffer);
        (0..buffer.line_count())
            .map(|row| {
                colors
                    .row(&align, row, &now[buffer.line_range(row)])
                    .map(Cow::into_owned)
            })
            .collect()
    }

    #[test]
    fn unchanged_text_keeps_every_row_colored() {
        let colors = colored("fn a\n\nx");
        let rows = shown(&colors, "fn a\n\nx");
        assert!(rows[0].as_ref().is_some_and(|h| h.len() == 1));
        assert!(rows[1].as_ref().is_some_and(|h| h.is_empty()));
        assert!(rows[2].is_some());
    }

    #[test]
    fn moving_lines_keeps_their_colors_without_waiting_for_a_recolor() {
        let old = "aaaa\nbb\ncccccc\ndd";
        let colors = colored(old);
        let was = shown(&colors, old);
        // "bb" and "cccccc" swapped.
        let rows = shown(&colors, "aaaa\ncccccc\nbb\ndd");
        assert_eq!(rows[0], was[0]);
        assert_eq!(rows[1], was[2]);
        assert_eq!(rows[2], was[1]);
        assert_eq!(rows[3], was[3]);
    }

    #[test]
    fn inserting_or_removing_lines_keeps_the_rows_below_and_above() {
        let old = "aaaa\nbb\ncccccc";
        let colors = colored(old);
        let was = shown(&colors, old);
        let rows = shown(&colors, "aaaa\nnew line\nbb\ncccccc");
        assert_eq!(rows[0], was[0]);
        assert_eq!(rows[2], was[1]);
        assert_eq!(rows[3], was[2]);
        let rows = shown(&colors, "aaaa\ncccccc");
        assert_eq!(
            (rows[0].clone(), rows[1].clone()),
            (was[0].clone(), was[2].clone())
        );
    }

    #[test]
    fn an_edited_line_keeps_the_colors_of_its_unchanged_ends() {
        let colors = Colors::new(
            "let x = 1;".into(),
            &[vec![
                span(0, 3, Some(1), false, false),
                span(8, 9, Some(2), false, false),
            ]],
        );
        // One character typed in the middle: the start keeps its span, the end moves by one.
        let rows = shown(&colors, "let xy = 1;");
        let spans: Vec<_> = rows[0]
            .as_ref()
            .unwrap()
            .iter()
            .map(|(r, _)| r.clone())
            .collect();
        assert_eq!(spans, [0..3, 9..10]);
        // A line with nothing in common stays plain.
        assert!(shown(&colors, "zzz")[0].is_none());
    }

    #[test]
    fn the_gutter_fits_the_widest_number_and_the_marker() {
        assert_eq!(gutter_width(9), 18. + 16. + 24.);
        assert_eq!(gutter_width(99), 18. + 16. + 24.);
        assert_eq!(gutter_width(100), 18. + 24. + 24.);
        assert_eq!(gutter_width(12_345), 18. + 40. + 24.);
    }

    #[test]
    fn the_text_changed_event_follows_the_text_and_not_the_cursor() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let (texts, summaries) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let (record, counted, summarized) = (seen.clone(), texts.clone(), summaries.clone());
        Application::headless().run(move |cx| {
            let editor = cx.new(|cx| Editor::new("a\nb".into(), cx));
            cx.subscribe(&editor, move |_, _: &TextChanged, _| {
                counted.set(counted.get() + 1)
            })
            .detach();
            cx.subscribe(&editor, move |_, _: &SummaryChanged, _| {
                summarized.set(summarized.get() + 1)
            })
            .detach();
            let steps: [fn(&mut Buffer); 7] = [
                |b| b.move_down(false),
                |b| b.select_all(),
                |b| b.insert("x"),
                |b| b.move_left(false),
                |b| b.insert("y"),
                |b| _ = b.undo(),
                |b| _ = b.undo(),
            ];
            for edit in steps {
                editor.update(cx, |e, cx| e.apply(cx, edit));
                record.borrow_mut().push(texts.get());
            }
            // Saving what is shown changes the flag, never the text.
            editor.update(cx, |e, cx| e.mark_persisted(e.text().to_string(), cx));
            record.borrow_mut().push(texts.get());
            // Discarding restores the saved text and says so.
            editor.update(cx, |e, cx| e.type_text("zz", cx));
            record.borrow_mut().push(texts.get());
            editor.update(cx, |e, cx| e.discard(cx));
            record.borrow_mut().push(texts.get());
            let (text, modified) =
                editor.read_with(cx, |e, _| (e.text().to_string(), e.modified()));
            record
                .borrow_mut()
                .push(usize::from(modified) + text.len() * 10);
            cx.spawn(async move |cx| {
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
        // cursor, selection, typed, cursor, typed, undo, undo, saved, typed, discarded, state
        assert_eq!(*seen.borrow(), [0, 0, 1, 1, 2, 3, 4, 4, 5, 6, 30]);
        assert!(summaries.get() > 0);
    }
}
