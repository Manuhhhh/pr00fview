//! A minimal multi-line editor over [`Buffer`]. The text rules live in the core; this file only
//! connects them to GPUI: keys, mouse, IME, clipboard and painting.
//!
//! It paints a gutter (line numbers and contract marks) beside the text, and the syntax colors
//! the parent hands over.
//!
//! Long lines either scroll sideways under a fixed gutter or wrap. A wrapped line takes
//! several screen rows and is numbered once; wrapping never changes the text. A *row* below is
//! a line of the document or a row of a comparison; a *screen row* is one painted line.
use crate::ui::theme::ink;
use crate::ui::theme::{self};
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::{HashMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    ops::Range,
    rc::Rc,
    time::{Duration, Instant},
};

use super::{
    aligned::{Aligned, Side, Tint, covered_lines},
    scrollbar,
    settings::{self, zf, zpx},
};
use crate::ui::keys;
use gpui::{
    Action, App, Bounds, ClipboardItem, Context, Element, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, HighlightStyle,
    InspectorElementId, IntoElement, KeyBinding, KeyBindingContextPredicate, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, Render, ScrollEvent,
    ScrollHandle, ShapedLine, SharedString, Style, TextAlign, TextRun, UTF16Selection,
    UnderlineStyle, Window, actions, anchored, deferred, div, fill, point, prelude::*, px,
    relative, rgb, rgba, size,
};
use pr00fview_core::domain::completion::{self, Completion};
use pr00fview_core::domain::keymap::Command;
use pr00fview_core::domain::{
    buffer::{self, Buffer},
    compare::Shown,
    dotenv::mask,
    highlight::LineSpans,
    overview,
    wrap::{self, Rows},
};

use super::style::{Highlights, line_highlights};

actions!(
    pr00fview_editor,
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
        Complete,
        Dismiss,
    ]
);

const CONTEXT: &str = "Pr00fviewEditor";
const TAB: &str = "    ";
/// Typing left alone this long starts a new undo step.
const TYPING_PAUSE: Duration = Duration::from_secs(1);

pub fn bind_keys(cx: &mut App) {
    // What was bound before is dropped: a changed key must not keep its old command.
    cx.clear_key_bindings();
    let context = KeyBindingContextPredicate::parse(CONTEXT).ok().map(Rc::new);
    let mut bind = |command, action: fn() -> Box<dyn Action>| {
        for chord in keys::chords(command) {
            let keys = chord.to_string();
            // A stored key that GPUI cannot read is left out.
            if let Ok(bound) = KeyBinding::load(&keys, action(), context.clone(), false, None, cx) {
                cx.bind_keys([bound]);
            }
        }
    };
    macro_rules! bind {
        ($($command:ident => $action:ident),+ $(,)?) => {
            $(bind(Command::$command, || Box::new($action));)+
        };
    }
    bind! {
        Left => Left, Right => Right, Up => Up, Down => Down,
        SelectLeft => SelectLeft, SelectRight => SelectRight,
        SelectUp => SelectUp, SelectDown => SelectDown,
        Home => Home, End => End, SelectHome => SelectHome, SelectEnd => SelectEnd,
        SelectAll => SelectAll, Backspace => Backspace, Delete => Delete,
        Enter => Enter, Tab => Tab, Complete => Complete, Cancel => Dismiss,
        Undo => Undo, Redo => Redo, Copy => Copy, Cut => Cut, Paste => Paste,
        WordLeft => WordLeft, WordRight => WordRight,
        SelectWordLeft => SelectWordLeft, SelectWordRight => SelectWordRight,
        DeleteWordBackward => DeleteWordBackward, DeleteWordForward => DeleteWordForward,
        MoveLinesUp => MoveLinesUp, MoveLinesDown => MoveLinesDown,
    }
}

/// Height of a row when nothing has been painted yet; the pane sets 23px at the default font.
const FALLBACK_LINE_HEIGHT: f32 = 23.;
/// Width of the number column minus its digits, then per digit, then the marker column.
const NUMBER_BASE: f32 = 18.;
const DIGIT: f32 = 8.;
const MARKER_COLUMN: f32 = 24.;
/// Space between the gutter and the text.
const TEXT_GAP: f32 = 8.;

fn tint_rgba(tint: Tint) -> u32 {
    let colors = theme::editor();
    match tint {
        Tint::Added => colors.added,
        Tint::Removed => colors.removed,
        Tint::Blank => ink::blank_row(),
    }
}

fn tint_color(tint: Tint) -> gpui::Rgba {
    rgba(tint_rgba(tint))
}

/// A gutter mark's color on its row, so no chosen background can hide a state or a sign.
fn on_row(color: u32, tint: Option<Tint>, active: bool) -> u32 {
    let colors = theme::editor();
    let under = if active {
        colors.current_line
    } else {
        let base = theme::surface(ink::page());
        tint.map_or(base, |tint| theme::blend(tint_rgba(tint), base))
    };
    theme::legible(color, under)
}

/// A comparison this editor is one column of, and where it sits in the scroll around it.
#[derive(Clone)]
pub struct Placed {
    pub aligned: Rc<Aligned>,
    pub scroll: ScrollHandle,
    /// Distance from the top of the scrolled content to the first row.
    pub top: Pixels,
    /// Cells a line wraps at, decided by the parent so its room matches; 0 does not wrap.
    pub columns: usize,
}

/// Width left for the text of one column of a comparison `total` wide, whose widest number
/// is `numbered`.
pub fn column_room(total: f32, split: bool, numbered: usize) -> f32 {
    let numbers = if split {
        gutter_width(numbered)
    } else {
        gutter_width(numbered) + number_column(numbered)
    };
    let column = if split { total / 2. } else { total };
    column - zf(numbers + TEXT_GAP)
}

/// Cells a line wraps at in `room`, clear of the vertical scrollbar.
pub fn wrap_columns(room: f32, advance: f32) -> usize {
    ((room - zf(scrollbar::WIDTH)) / advance.max(1.))
        .floor()
        .max(1.) as usize
}

/// The horizontal offset that shows `head` and, when both fit, the `anchor` of the
/// selection, in a viewport `view` wide, keeping `margin` around them.
fn pan_to(offset: f32, view: f32, margin: f32, anchor: f32, head: f32) -> f32 {
    let show = |offset: f32, x: f32| {
        if x - margin < offset {
            (x - margin).max(0.)
        } else if x + margin > offset + view {
            x + margin - view
        } else {
            offset
        }
    };
    show(show(offset, anchor), head)
}

/// Total width of the gutter for a file of `lines` lines.
fn gutter_width(lines: usize) -> f32 {
    number_column(lines) + theme::text_size(MARKER_COLUMN)
}

fn number_column(lines: usize) -> f32 {
    theme::text_size(NUMBER_BASE + lines.to_string().len().max(2) as f32 * DIGIT)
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
            // As the buffer reads them, without their line break.
            let line = piece.strip_suffix('\r').unwrap_or(piece);
            ranges.push(start..start + line.len());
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
                run.color = theme::syntax_color(color);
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

/// Sideways scroll of the text, in pixels: where it is, how far it goes and the room shown.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Pan {
    pub offset: f32,
    pub max: f32,
    pub view: f32,
}

/// How the rows lay out on screen, and what that was computed from.
#[derive(Default)]
struct Layout {
    text_hash: u64,
    columns: usize,
    aligned: Option<Rc<Aligned>>,
    /// Screen rows of each row; `None` when every row takes one.
    rows: Option<Rows>,
    /// Cells of the widest line, of either side, when lines do not wrap.
    widest: usize,
}

/// A prepared piece of a line: the whole line, or one of the screen rows it wraps into.
#[derive(Clone, Copy)]
struct Place {
    screen: usize,
    row: usize,
    line: usize,
    /// The line ends here.
    end: bool,
}

/// What the last paint measured, for mouse hit-testing and the IME.
#[derive(Default)]
struct Laid {
    lines: Vec<ShapedLine>,
    /// Byte offset where each prepared line starts.
    starts: Vec<usize>,
    /// Where each prepared line goes: only rows near the viewport are shaped, and a
    /// comparison has rows without a line.
    places: Vec<Place>,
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

/// Emitted when the pointer comes over another character, with its byte offset and where
/// it is in the window; `None` when it is over no text.
pub struct Pointed(pub Option<(usize, Point<Pixels>)>);

impl EventEmitter<Pointed> for Editor {}

/// Emitted on Ctrl+click on a character; carries its byte offset.
pub struct DefinitionAsked(pub usize);

impl EventEmitter<DefinitionAsked> for Editor {}

/// Emitted when suggestions are wanted at the cursor; carries its byte offset and the
/// request to answer with `offer`.
pub struct Completing {
    pub offset: usize,
    pub request: u64,
}

impl EventEmitter<Completing> for Editor {}

/// Emitted when Ctrl is held over a word: whether it leads somewhere is answered with
/// `link`.
pub struct LinkAsked(pub Range<usize>);

impl EventEmitter<LinkAsked> for Editor {}

/// Emitted on a right press on the text; carries the byte offset and where it was.
pub struct MenuAsked(pub usize, pub Point<Pixels>);

impl EventEmitter<MenuAsked> for Editor {}

/// Emitted when the gutter is pressed on a row that has a function; carries the row.
pub struct LineClicked(pub usize);

impl EventEmitter<LineClicked> for Editor {}

/// Emitted when a fold of a comparison is pressed; carries the first line it hides.
pub struct FoldClicked(pub usize);

impl EventEmitter<FoldClicked> for Editor {}

/// Emitted when a side that cannot be edited is pressed; carries the line.
pub struct Pressed(pub usize);

impl EventEmitter<Pressed> for Editor {}

pub struct Editor {
    shown: (usize, bool),
    text_hash: u64,
    buffer: Buffer,
    focus: FocusHandle,
    scroll: ScrollHandle,
    marked: Option<Range<usize>>,
    /// When the text or the cursor was last acted on.
    touched: Option<Instant>,
    laid: Laid,
    selecting: bool,
    /// The press under way is taken: what surrounds the editor leaves it alone.
    press_taken: bool,
    single_line: bool,
    /// Lines wrap whatever the setting of the code says.
    wraps: bool,
    /// Several lines of plain text, without a gutter.
    bare: bool,
    colors: Option<Colors>,
    /// How the buffer lines up with `colors`; recomputed whenever either changes.
    align: Align,
    /// Set by the parent on every frame; one entry per line while it applies.
    marks: Vec<Option<Mark>>,
    squiggles: Vec<Squiggle>,
    /// Whether syntax colors are on (key `c`).
    colored: bool,
    /// Where the gutter was last painted, for presses.
    gutter: Option<Bounds<Pixels>>,
    /// Set by the parent on every frame while the document is shown against another text.
    diff: Option<Placed>,
    /// Where the old side of a two-column comparison was last painted, for presses.
    old_column: Option<Bounds<Pixels>>,
    /// The text of an index or of a commit: it can be read and copied, never changed.
    read_only: bool,
    /// What is painted in place of the text while the values of a `.env` file are covered.
    /// Offsets are the same in both.
    cover: Option<String>,
    /// A password: all of it is covered, always, and it is never copied.
    secret: bool,
    /// The line whose value is being written: it is not covered until the cursor leaves it.
    writing: Option<usize>,
    /// The same for the old side of a comparison, and the side it was made from.
    old_cover: Option<(Rc<Side>, Vec<SharedString>)>,
    layout: Layout,
    /// Cells a line wraps at outside a comparison, as last painted.
    columns: usize,
    pan: Rc<Cell<Pan>>,
    /// The cursor moved: the next paint brings it into view sideways.
    reveal_x: bool,
    /// The character the pointer was last reported over.
    pointed: Option<usize>,
    suggestions: Suggestions,
    /// The word under the pointer while Ctrl is held, and whether it leads somewhere.
    link: Option<(Range<usize>, bool)>,
    /// What was just jumped to, and when: its background fades out.
    flash: Option<(Range<usize>, Instant)>,
    overview: Overview,
    /// Set by the parent on every frame: the keywords of the project's search and of Ctrl+F,
    /// empty while they are not in use.
    searches: [String; 2],
    /// What the last search in the text found, with the text and the keyword it was for.
    found: RefCell<Option<(u64, String, Found)>>,
    /// The matches lit behind the lines on screen; what was jumped to is `flash`.
    lit_matches: RefCell<Option<Lit>>,
}

/// The color of each kind of match, in the order they are drawn.
fn mark_colors() -> [u32; 3] {
    [ink::mark_project(), ink::mark_find(), ink::mark_selection()]
}

/// Where the matches of a line that starts at byte `start` are lit, from left to right in
/// pixels, only for those within `view`: a long line may have any number out of sight.
/// `glyphs` are the bytes of the line each one draws and where, in one pass for all of them.
fn lit_spans(
    found: &[Range<usize>],
    start: usize,
    glyphs: impl Iterator<Item = (usize, Pixels)>,
    width: Pixels,
    view: Range<Pixels>,
) -> Vec<Range<Pixels>> {
    let seen: Vec<_> = glyphs
        .filter(|(_, x)| view.start <= *x && *x <= view.end)
        .collect();
    let indices = || seen.iter().map(|(index, _)| *index);
    let Some((first, last)) = indices().min().zip(indices().max()) else {
        return Vec::new();
    };
    let place = |at: usize| {
        let at = at.saturating_sub(start);
        let glyph = seen.iter().find(|(index, _)| *index >= at);
        glyph.map_or(width.min(view.end), |(_, x)| *x)
    };
    let from = found.partition_point(|found| found.end <= start + first);
    found[from..]
        .iter()
        .take_while(|found| found.start <= start + last)
        .map(|found| place(found.start)..place(found.end))
        .collect()
}

/// How strongly the matches are lit behind the text.
const LIT: f32 = 0.3;

/// What is lit behind the lines on screen, by the same kinds as the marks of [`Overview`],
/// and what it was found for.
struct Lit {
    text_hash: u64,
    window: Range<usize>,
    selection: Range<usize>,
    searches: [String; 2],
    found: Rc<[Vec<Range<usize>>; 3]>,
}

/// The matches of a search, shared with whoever draws them.
pub type Found = Rc<Vec<Range<usize>>>;

/// How long a search waits for the text, the selection and the keywords to settle.
const SETTLE: Duration = Duration::from_millis(60);

/// The lines marked along the scrollbar, in the order they are drawn: what the project's
/// search finds, what Ctrl+F finds and what is selected.
#[derive(Default)]
struct Overview {
    /// The text, the selection and the keywords that `lines` answer to, or will soon.
    text_hash: u64,
    selection: Range<usize>,
    searches: [String; 2],
    covered: bool,
    lines: [Vec<usize>; 3],
    /// The search on its way; another one takes its place.
    search: Option<gpui::Task<()>>,
}

/// How long what was jumped to stays lit.
const FLASH: Duration = Duration::from_millis(600);

/// The list of suggestions for the word being typed.
#[derive(Default)]
struct Suggestions {
    /// Where the word starts; `None` while nothing is being suggested.
    from: Option<usize>,
    /// Answers to an older request are dropped.
    request: u64,
    /// The words of the text, shown until a server answers and after what it says.
    words: Vec<Completion>,
    shown: Vec<Completion>,
    chosen: usize,
}

/// Suggestions seen at once.
const ROWS: usize = 8;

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
            touched: None,
            laid: Laid::default(),
            selecting: false,
            press_taken: false,
            single_line: false,
            wraps: false,
            bare: false,
            colors: None,
            align: Align::default(),
            marks: Vec::new(),
            squiggles: Vec::new(),
            colored: true,
            gutter: None,
            diff: None,
            old_column: None,
            read_only: false,
            cover: None,
            secret: false,
            writing: None,
            old_cover: None,
            layout: Layout::default(),
            columns: 0,
            pan: Rc::default(),
            reveal_x: false,
            pointed: None,
            suggestions: Suggestions::default(),
            link: None,
            flash: None,
            overview: Overview::default(),
            searches: Default::default(),
            found: RefCell::default(),
            lit_matches: RefCell::default(),
        }
    }

    /// The byte offset of the cursor.
    pub fn cursor(&self) -> usize {
        self.buffer.cursor()
    }

    /// Reports the character under the pointer when it is another one.
    fn point_at(&mut self, over: Option<(usize, Point<Pixels>)>, cx: &mut Context<Self>) {
        let offset = over.map(|o| o.0);
        if offset != self.pointed {
            self.pointed = offset;
            cx.emit(Pointed(over));
        }
    }

    /// A side of a comparison that is not the working file.
    pub fn read_only(text: String, cx: &mut Context<Self>) -> Self {
        Self {
            read_only: true,
            ..Self::new(text, cx)
        }
    }

    /// Like `set_view`, set by the parent while it renders: it does not repaint. With a
    /// comparison the editor does not scroll: its parent does.
    pub fn set_diff(&mut self, diff: Option<Placed>) {
        if !diff.as_ref().is_some_and(|d| d.aligned.split) {
            self.old_column = None;
        }
        self.diff = diff;
        self.cover_old();
        self.remap();
    }

    /// Covers the values of a `.env` file, or shows them. Set like `set_view`.
    pub fn set_covered(&mut self, covered: bool) {
        if covered != self.cover.is_some() {
            self.writing = None;
            self.cover = covered.then(|| mask(self.buffer.text()));
            // What was suggested came from the text.
            self.dismiss();
            self.cover_old();
        }
    }

    /// Makes it the field of a password, or of any text.
    pub fn set_secret(&mut self, secret: bool) {
        self.secret = secret;
        self.cover = secret.then(String::new);
        self.cover_again();
    }

    /// Covers the text again, all of it but the line being written.
    fn cover_again(&mut self) {
        if self.cover.is_none() {
            return;
        }
        if self.secret {
            self.cover = Some("*".repeat(self.buffer.text().len()));
            return;
        }
        let text = self.buffer.text();
        let mut cover = mask(text);
        if let Some(line) = self.writing {
            let range = self
                .buffer
                .line_range(line.min(self.buffer.line_count() - 1));
            cover.replace_range(range.clone(), &text[range]);
        }
        self.cover = Some(cover);
    }

    /// The line being written was left.
    pub fn cover_written(&mut self) {
        if self.writing.take().is_some() {
            self.cover_again();
        }
    }

    /// Whether what is typed now is a value of its own: nothing covered stays on the line.
    fn starts_value(&self) -> bool {
        let selection = self.buffer.selection();
        let start = self.buffer.line_range(self.line()).start;
        let end = self
            .buffer
            .line_range(self.buffer.line_of(selection.end))
            .end;
        let (text, painted) = (self.buffer.text(), self.painted());
        let same = |r: Range<usize>| text[r.clone()] == painted[r];
        same(start.min(selection.start)..selection.start) && same(selection.end..end)
    }

    /// Follows the line being written after an edit or a move of the cursor. `before` is the
    /// line and the lines there were, for an edit that starts a value.
    fn follow_writing(&mut self, before: Option<(usize, usize)>) {
        if self.cover.is_none() || self.secret {
            return;
        }
        let (line, lines) = (self.line(), self.buffer.line_count());
        let writing = match before {
            // Joined lines bring what was covered on the other one.
            Some((was, count)) => {
                (lines > count || (lines == count && line == was)).then_some(line)
            }
            None => None,
        };
        if writing != self.writing {
            self.writing = writing;
            self.cover_again();
        }
    }

    fn cover_old(&mut self) {
        let old = self.diff.as_ref().map(|d| &d.aligned.old);
        let Some(old) = old.filter(|_| self.cover.is_some()) else {
            self.old_cover = None;
            return;
        };
        if !matches!(&self.old_cover, Some((made, _)) if Rc::ptr_eq(made, old)) {
            self.old_cover = Some((old.clone(), covered_lines(&old.lines)));
        }
    }

    /// The text as painted.
    pub(super) fn painted(&self) -> &str {
        self.cover.as_deref().unwrap_or(self.buffer.text())
    }

    fn old_painted(&self) -> Option<&[SharedString]> {
        self.old_cover.as_ref().map(|(_, lines)| &lines[..])
    }

    /// Cells a line wraps at; 0 when it does not.
    fn wrap_at(&self) -> usize {
        if self.single_line || !(self.wraps || settings::wrapped()) {
            return 0;
        }
        self.diff.as_ref().map_or(self.columns, |d| d.columns)
    }

    /// Lays the rows out again when the text, the comparison or the width changed. Outside
    /// a comparison the row at the top of the viewport stays there.
    fn remap(&mut self) {
        let columns = self.wrap_at();
        let aligned = self.diff.as_ref().map(|d| d.aligned.clone());
        let layout = &self.layout;
        let same = match (&layout.aligned, &aligned) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same && layout.text_hash == self.text_hash && layout.columns == columns {
            return;
        }
        let buffer = &self.buffer;
        let line =
            |n: usize| (n < buffer.line_count()).then(|| &buffer.text()[buffer.line_range(n)]);
        let old = |n: usize| {
            aligned
                .as_ref()
                .and_then(|d| d.old.lines.get(n))
                .map_or("", |l| l.as_ref())
        };
        let lines = 0..buffer.line_count();
        let rows = (columns > 0 && !self.single_line).then(|| match &aligned {
            Some(d) => {
                wrap::comparison_rows(&d.shown, d.split, old, |n| line(n).unwrap_or(""), columns)
            }
            None => Rows::new(
                lines
                    .clone()
                    .map(|n| wrap::segments(line(n).unwrap_or(""), columns).len()),
            ),
        });
        let widest = if columns > 0 || self.single_line {
            0
        } else {
            let old = aligned.iter().flat_map(|d| d.old.lines.iter());
            lines
                .filter_map(line)
                .chain(old.map(|l| l.as_ref()))
                .map(wrap::width)
                .max()
                .unwrap_or(0)
        };
        let height = f32::from(self.laid.line_height);
        let top = -f32::from(self.scroll.offset().y);
        let standalone = aligned.is_none() && self.layout.aligned.is_none();
        let anchor = (standalone && height > 0. && top > 0.).then(|| {
            let screen = (top / height) as usize;
            let (row, _) = self.row_at(screen);
            (row, top - screen as f32 * height)
        });
        let rewrapped = self.layout.columns != columns;
        self.layout = Layout {
            text_hash: self.text_hash,
            columns,
            aligned,
            rows,
            widest,
        };
        if rewrapped && let Some((row, within)) = anchor {
            let y = self.first_screen(row) as f32 * height + within;
            self.scroll
                .set_offset(point(self.scroll.offset().x, px(-y)));
        }
    }

    /// Screen rows of everything.
    pub(in crate::ui) fn screen_rows(&self) -> usize {
        self.layout
            .rows
            .as_ref()
            .map_or_else(|| self.visual_rows(), Rows::total)
    }

    /// The first screen row of `row`.
    fn first_screen(&self, row: usize) -> usize {
        self.layout.rows.as_ref().map_or(row, |r| r.first(row))
    }

    /// Screen rows `row` takes.
    fn screen_height(&self, row: usize) -> usize {
        self.layout.rows.as_ref().map_or(1, |r| r.height(row))
    }

    /// The row on screen row `screen`, and the screen row within it.
    fn row_at(&self, screen: usize) -> (usize, usize) {
        self.layout
            .rows
            .as_ref()
            .map_or((screen, 0), |r| r.at(screen))
    }

    /// The screen row that shows the byte `offset`.
    fn screen_of(&self, offset: usize) -> usize {
        let line = self.buffer.line_of(offset);
        let first = self.first_screen(self.visual_row(line));
        let columns = self.wrap_at();
        if columns == 0 {
            return first;
        }
        let range = self.buffer.line_range(line);
        let rows = wrap::segments(&self.buffer.text()[range.clone()], columns);
        first + wrap::segment_of(&rows, offset - range.start)
    }

    /// Up or down one screen row.
    fn move_vertical(&mut self, down: bool, extend: bool, cx: &mut Context<Self>) {
        let columns = self.wrap_at();
        self.apply(cx, |b| match (columns, down) {
            (0, false) => b.move_up(extend),
            (0, true) => b.move_down(extend),
            _ => b.move_row(down, extend, columns),
        });
    }

    /// Keeps what is on screen in place when everything is redrawn `ratio` times as big.
    pub fn rescale(&mut self, ratio: f32) {
        let offset = self.scroll.offset();
        self.scroll.set_offset(point(offset.x, offset.y * ratio));
        self.laid.line_height *= ratio;
        let pan = self.pan.get();
        self.pan.set(Pan {
            offset: pan.offset * ratio,
            max: pan.max * ratio,
            view: pan.view,
        });
    }

    /// Scrolls sideways by the wheel; `true` when the gesture was taken.
    fn wheel(&mut self, event: &ScrollEvent, window: &mut Window) -> bool {
        let delta = event.delta.pixel_delta(window.line_height());
        let pan = self.pan.get();
        if pan.max <= 0. || f32::from(delta.x).abs() <= f32::from(delta.y).abs() {
            return false;
        }
        self.pan_by(-f32::from(delta.x));
        true
    }

    fn pan_by(&mut self, by: f32) {
        let pan = self.pan.get();
        self.pan.set(Pan {
            offset: (pan.offset + by).clamp(0., pan.max),
            ..pan
        });
    }

    /// Adapts to the room the text is painted in; `true` when the next frame differs.
    fn measure(&mut self, width: f32, advance: f32, window: &mut Window) -> bool {
        if self.single_line {
            return false;
        }
        let before = (self.screen_rows(), self.pan.get().offset);
        self.laid.line_height = window.line_height();
        if self.diff.is_none() && (self.wraps || settings::wrapped()) {
            self.columns = wrap_columns(width, advance);
        }
        let columns = self.layout.columns;
        self.remap();
        // A jump made before the lines were wrapped is brought back into view.
        if self.reveal_x && columns != self.layout.columns {
            self.reveal_cursor();
        }
        let mut pan = Pan {
            view: width,
            ..Pan::default()
        };
        if self.wrap_at() == 0 {
            let cursor = self.buffer.cursor();
            let line = self.buffer.line_of(cursor);
            let range = self.buffer.line_range(line);
            // The line of the cursor is measured as shaped: fonts may stray from the cells.
            let shaped = plain_line(&self.painted()[range.clone()], window);
            let extent = f32::from(shaped.width).max(self.layout.widest as f32 * advance);
            let margin = 2. * advance;
            let shown = width - zf(scrollbar::WIDTH);
            pan.max = (extent + margin - shown).max(0.);
            pan.offset = self.pan.get().offset;
            if self.reveal_x {
                let x = |at: usize| f32::from(shaped.x_for_index(at - range.start));
                let selection = self.buffer.selection();
                let other = if cursor == selection.end {
                    selection.start
                } else {
                    selection.end
                };
                let anchor = if range.contains(&other) || other == range.end {
                    other
                } else {
                    cursor
                };
                pan.offset = pan_to(pan.offset, shown, margin, x(anchor), x(cursor));
            }
            pan.offset = pan.offset.clamp(0., pan.max);
        }
        self.reveal_x = false;
        self.pan.set(pan);
        before != (self.screen_rows(), pan.offset)
    }

    fn aligned(&self) -> Option<&Aligned> {
        self.diff.as_ref().map(|d| &*d.aligned)
    }

    /// Zero-based line of the cursor.
    pub fn line(&self) -> usize {
        self.buffer.line_of(self.buffer.cursor())
    }

    /// Puts the cursor at the start of `row` without selecting it, and shows it.
    pub fn cursor_to(&mut self, row: usize, cx: &mut Context<Self>) {
        let row = row.min(self.line_count() - 1);
        self.apply(cx, |b| b.set_cursor(b.line_range(row).start));
    }

    /// Scrolls the cursor on screen again, after the rows around it changed.
    pub fn show_cursor(&mut self, cx: &mut Context<Self>) {
        self.reveal_cursor();
        cx.notify();
    }

    /// The scroll the rows move in, and the distance from its top to the first row.
    fn scrolling(&self) -> (&ScrollHandle, Pixels) {
        self.diff
            .as_ref()
            .map_or((&self.scroll, px(0.)), |d| (&d.scroll, d.top))
    }

    fn visual_rows(&self) -> usize {
        self.aligned()
            .map_or(self.buffer.line_count(), |d| d.shown.len())
    }

    fn visual_row(&self, line: usize) -> usize {
        self.aligned().map_or(line, |d| d.row_of(line))
    }

    /// The document line shown on a visual row, if it holds one.
    fn line_on(&self, visual: usize) -> Option<usize> {
        match self.aligned() {
            Some(diff) => diff.row(visual).and_then(|r| r.new),
            None => Some(visual),
        }
        .filter(|&line| line < self.buffer.line_count())
    }

    fn row_height(&self) -> Pixels {
        if self.laid.line_height > px(0.) {
            self.laid.line_height
        } else {
            zpx(theme::text_line(FALLBACK_LINE_HEIGHT))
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

    /// The keywords marked along the scrollbar; set like `set_view`.
    pub fn set_searches(&mut self, searches: [&str; 2]) {
        for (kept, given) in self.searches.iter_mut().zip(searches) {
            if kept != given {
                *kept = given.to_owned();
            }
        }
    }

    /// Where `query` appears, ignoring case. Asking again while nothing changed is free.
    pub fn occurrences(&self, query: &str) -> Found {
        let mut last = self.found.borrow_mut();
        if let Some((hash, asked, found)) = &*last
            && *hash == self.text_hash
            && asked == query
        {
            return found.clone();
        }
        let found = Rc::new(buffer::occurrences(self.buffer.text(), query));
        *last = Some((self.text_hash, query.to_owned(), found.clone()));
        found
    }

    /// The selected text, when the rest of the file is searched for it. Not that of a covered
    /// file, whose repeated values would show, nor what a search already marks.
    fn marked_fragment(&self) -> Option<&str> {
        let selected = &self.buffer.text()[self.selection()];
        let searched = || {
            let selected = selected.to_lowercase();
            self.searches.iter().any(|s| s.to_lowercase() == selected)
        };
        (self.cover.is_none() && overview::searchable(selected) && !searched()).then_some(selected)
    }

    /// Looks again for what is marked along the scrollbar when any of it changed: off this
    /// thread, and once it stops changing.
    fn refresh_overview(&mut self, cx: &mut Context<Self>) {
        let (hash, selection) = (self.text_hash, self.selection());
        let covered = self.cover.is_some();
        let seen = &mut self.overview;
        if seen.text_hash == hash
            && seen.selection == selection
            && seen.searches == self.searches
            && seen.covered == covered
        {
            return;
        }
        // Marks of something else are worse than none; those of an edited text barely move.
        if seen.selection != selection || seen.covered != covered {
            seen.lines[2].clear();
        }
        for at in 0..2 {
            if seen.searches[at] != self.searches[at] {
                seen.lines[at].clear();
            }
        }
        seen.text_hash = hash;
        seen.selection = selection;
        seen.covered = covered;
        seen.searches.clone_from(&self.searches);
        if self.searches.iter().all(String::is_empty) && self.marked_fragment().is_none() {
            self.overview.search = None;
            self.overview.lines = Default::default();
            return;
        }
        self.overview.search = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            let job = this.read_with(cx, |e, cx| {
                let text = e.buffer.text().to_owned();
                let fragment = e.marked_fragment().map(str::to_owned);
                let [project, find] = e.searches.clone();
                cx.background_executor().spawn(async move {
                    [
                        overview::lines_of_search(&text, &project),
                        overview::lines_of_search(&text, &find),
                        fragment.map_or_else(Vec::new, |f| overview::lines_of_fragment(&text, &f)),
                    ]
                })
            });
            let Ok(job) = job else {
                return;
            };
            let lines = job.await;
            this.update(cx, |e, cx| {
                e.overview.lines = lines;
                cx.notify();
            })
            .ok();
        }));
    }

    /// The matches to light among the bytes of `window`, which holds whole lines. Only those
    /// lines are searched, and only when they or what is looked for change. Nothing is lit in
    /// a covered file, where it would tell what is under the cover.
    fn matches_in(&self, window: Range<usize>) -> Rc<[Vec<Range<usize>>; 3]> {
        if self.single_line || self.bare || self.diff.is_some() || self.cover.is_some() {
            return Rc::default();
        }
        let selection = self.selection();
        let mut last = self.lit_matches.borrow_mut();
        if let Some(lit) = &*last
            && lit.text_hash == self.text_hash
            && lit.window == window
            && lit.selection == selection
            && lit.searches == self.searches
        {
            return lit.found.clone();
        }
        let text = self.buffer.text();
        let [project, find] = &self.searches;
        let mut fragments = self.marked_fragment().map_or_else(Vec::new, |fragment| {
            overview::fragments_in(text, window.clone(), fragment)
        });
        // The selection has its own background.
        fragments.retain(|found| *found != selection);
        let found = Rc::new([
            overview::searches_in(text, window.clone(), project),
            overview::searches_in(text, window.clone(), find),
            fragments,
        ]);
        *last = Some(Lit {
            text_hash: self.text_hash,
            window,
            selection,
            searches: self.searches.clone(),
            found: found.clone(),
        });
        found
    }

    /// The marks along a `track` that stands for `height` pixels of text, at least `apart`.
    fn overview_ticks(&self, height: f32, track: f32, apart: f32) -> Vec<(u32, Vec<f32>)> {
        let row = f32::from(self.row_height());
        let place = |line| (self.first_screen(line) as f32 + 0.5) * row / height * track;
        // Until an edited text is searched again, some may be of lines it no longer has.
        let count = self.buffer.line_count();
        let kept = |lines: &[usize]| lines.partition_point(|line| *line < count);
        mark_colors()
            .into_iter()
            .zip(&self.overview.lines)
            .map(|(color, lines)| {
                let lines = &lines[..kept(lines)];
                (color, overview::ticks(lines, apart, place))
            })
            .collect()
    }

    /// The stretches a language server has something to say about; set like `set_view`.
    pub fn set_squiggles(&mut self, squiggles: Vec<Squiggle>) {
        self.squiggles = squiggles;
    }

    /// Puts the saved text back, dropping every edit and the undo history.
    pub fn discard(&mut self, cx: &mut Context<Self>) {
        self.writing = None;
        self.buffer = Buffer::new(self.buffer.persisted().to_string());
        self.marked = None;
        self.changed(cx);
    }

    /// Puts back an edit kept from before, over the text it started from; one undo returns.
    pub fn restore(&mut self, text: &str, cx: &mut Context<Self>) {
        self.apply(cx, |b| {
            b.select_all();
            b.insert(text);
            b.end_run();
            b.set_cursor(0);
        });
    }

    /// Takes what is on disk in place of an unedited draft, keeping the cursor's line and
    /// column and the scroll.
    pub fn reload(&mut self, text: String, cx: &mut Context<Self>) {
        let (line, column) = self.buffer.line_col();
        self.writing = None;
        self.buffer = Buffer::new(text);
        let line = self
            .buffer
            .line_range(line.min(self.buffer.line_count() - 1));
        let in_line = &self.buffer.text()[line.clone()];
        let offset = in_line
            .char_indices()
            .nth(column)
            .map_or(line.end, |(at, _)| line.start + at);
        self.buffer.set_cursor(offset);
        self.marked = None;
        self.changed(cx);
    }

    pub fn search_input(cx: &mut Context<Self>) -> Self {
        Self {
            single_line: true,
            ..Self::new(String::new(), cx)
        }
    }

    /// A box for a few paragraphs.
    pub fn text_box(cx: &mut Context<Self>) -> Self {
        Self {
            bare: true,
            ..Self::new(String::new(), cx)
        }
    }

    /// A text box for prose, such as a message: it always wraps, and the `[Image#n]` mark
    /// of a pasted image behaves as one character.
    pub fn message_box(cx: &mut Context<Self>) -> Self {
        Self {
            wraps: true,
            buffer: Buffer::new("").with_atomic_marks(),
            ..Self::text_box(cx)
        }
    }

    /// Replaces the whole text, with nothing to undo back to.
    pub fn reset(&mut self, text: &str, cx: &mut Context<Self>) {
        self.buffer.restart(text);
        self.marked = None;
        self.changed(cx);
    }

    pub fn clear_query(&mut self, cx: &mut Context<Self>) {
        debug_assert!(self.single_line || self.bare);
        self.buffer.restart("");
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

    pub fn copy(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    pub fn cut(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.mutate(cx, Buffer::delete_backward);
        }
    }

    pub fn paste(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            if self.single_line {
                self.type_text(text.lines().next().unwrap_or(""), cx);
            } else {
                self.type_text(&text, cx);
            }
        }
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.apply(cx, Buffer::select_all);
    }

    /// Makes the text read `new` as one undo step, the cursor staying where it was.
    pub fn rewrite(&mut self, new: &str, cx: &mut Context<Self>) {
        let cursor = self.buffer.cursor();
        let end = self.buffer.text().len();
        self.mutate(cx, |b| {
            b.select(0..end);
            b.insert(new);
            b.set_cursor(cursor.min(new.len()));
        });
    }

    /// A right press: the cursor goes there unless it is on the selection.
    fn on_right_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only || self.single_line || self.bare {
            return;
        }
        window.prevent_default();
        window.focus(&self.focus, cx);
        let at = self.offset_at(event.position);
        if !self.buffer.selection().contains(&at) {
            self.apply(cx, |b| b.set_cursor(at));
            self.reveal_x = false;
        }
        cx.emit(MenuAsked(at, event.position));
    }

    /// Types `text` at the cursor, as the keyboard would.
    pub fn type_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.mutate(cx, |b| b.insert_typed(text));
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        self.mutate(cx, |b| {
            b.undo();
        });
        // It may bring back a value that was already there.
        self.cover_written();
    }

    /// Whether a list of suggestions is on screen.
    pub fn suggesting(&self) -> bool {
        self.suggestions.from.is_some() && !self.suggestions.shown.is_empty()
    }

    fn dismiss(&mut self) {
        self.suggestions.from = None;
        self.suggestions.shown.clear();
        self.suggestions.request += 1;
    }

    /// Suggests for the word at the cursor. `asked` shows the list with nothing typed.
    fn suggest(&mut self, asked: bool, cx: &mut Context<Self>) {
        self.dismiss();
        // The words of the text would show what is covered.
        if self.read_only || self.single_line || self.bare || self.cover.is_some() {
            return;
        }
        let cursor = self.buffer.cursor();
        let text = self.buffer.text();
        let from = completion::word_start(text, cursor);
        let member = text[..from].ends_with('.') || text[..from].ends_with("::");
        if !asked && from == cursor && !member {
            return;
        }
        let words = if member {
            Vec::new()
        } else {
            completion::words(text, from..cursor)
        };
        let s = &mut self.suggestions;
        (s.from, s.chosen) = (Some(from), 0);
        (s.shown, s.words) = (words.clone(), words);
        cx.emit(Completing {
            offset: cursor,
            request: s.request,
        });
        cx.notify();
    }

    /// What a server suggests for `request`: it goes before the words of the text.
    pub fn offer(&mut self, request: u64, offered: Vec<Completion>, cx: &mut Context<Self>) {
        let Some(from) = self.suggestions.from else {
            return;
        };
        if request != self.suggestions.request || offered.is_empty() {
            return;
        }
        let typed = &self.buffer.text()[from..self.buffer.cursor()];
        let mut shown: Vec<_> = offered
            .into_iter()
            .filter(|c| completion::begins(&c.label, typed) && c.insert != typed)
            .collect();
        let words = std::mem::take(&mut self.suggestions.words);
        for word in words {
            if !shown.iter().any(|c| c.insert == word.insert) {
                shown.push(word);
            }
        }
        (self.suggestions.shown, self.suggestions.chosen) = (shown, 0);
        cx.notify();
    }

    /// Moves along the list, around its ends. `false` when there is no list.
    fn choose(&mut self, down: bool, cx: &mut Context<Self>) -> bool {
        if !self.suggesting() {
            return false;
        }
        let count = self.suggestions.shown.len();
        let step = if down { 1 } else { count - 1 };
        self.suggestions.chosen = (self.suggestions.chosen + step) % count;
        cx.notify();
        true
    }

    /// Writes the suggestion at `index` over the word being typed.
    fn accept(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        let (Some(from), Some(item)) = (self.suggestions.from, self.suggestions.shown.get(index))
        else {
            return false;
        };
        let insert = item.insert.clone();
        let typed = from..self.buffer.cursor();
        self.mutate(cx, |b| {
            b.select(typed);
            b.insert_typed(&insert);
        });
        true
    }

    /// The list, under the word it completes.
    fn suggestion_list(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let s = &self.suggestions;
        let from = s.from.filter(|_| !s.shown.is_empty())?;
        let bounds = self.laid.bounds?;
        let line = self.buffer.line_of(from);
        let row = (0..self.laid.places.len())
            .rev()
            .find(|&i| self.laid.places[i].line == line && self.laid.starts[i] <= from)?;
        let shaped = self.laid.lines.get(row)?;
        let x = shaped.x_for_index((from - self.laid.starts[row]).min(shaped.len()));
        let screen = self.laid.places[row].screen + 1;
        let at = point(
            bounds.left() + x - px(self.pan.get().offset),
            bounds.top() + self.laid.line_height * screen as f32,
        );
        let first = s.chosen.saturating_sub(ROWS - 1);
        let rows = s.shown.iter().enumerate().skip(first).take(ROWS);
        let list = div()
            .occlude()
            .flex()
            .flex_col()
            .py(zpx(3.))
            .min_w(zpx(220.))
            .max_w(zpx(520.))
            .bg(rgb(ink::raised()))
            .border_1()
            .border_color(rgb(ink::surface_edge()))
            .rounded(zpx(6.))
            .text_size(zpx(13.))
            .children(rows.map(|(i, item)| {
                div()
                    .id(("suggestion", i))
                    .flex()
                    .justify_between()
                    .gap(zpx(18.))
                    .px(zpx(9.))
                    .py(zpx(2.))
                    .text_color(rgb(ink::text()))
                    .when(i == s.chosen, |el| el.bg(rgb(ink::selected())))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, _, _, cx| {
                            e.accept(i, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .child(div().flex_none().child(item.label.clone()))
                    .children(item.detail.clone().map(|detail| {
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(ink::muted()))
                            .child(detail)
                    }))
            }));
        Some(deferred(
            anchored().position(at).snap_to_window().child(list),
        ))
    }

    /// Follows the word under the pointer at `position` while Ctrl is held.
    fn point_link(&mut self, position: Point<Pixels>, held: bool, cx: &mut Context<Self>) {
        let word = (held && !self.selecting && self.over_text(position))
            .then(|| completion::word_at(self.buffer.text(), self.offset_at(position)))
            .filter(|word| !word.is_empty());
        if word.as_ref() == self.link.as_ref().map(|(word, _)| word) {
            return;
        }
        if self.link.take().is_some_and(|(_, leads)| leads) {
            cx.notify();
        }
        if let Some(word) = word {
            self.link = Some((word.clone(), false));
            cx.emit(LinkAsked(word));
        }
    }

    /// `word` leads somewhere: it is underlined if the pointer is still on it.
    pub fn link(&mut self, word: Range<usize>, cx: &mut Context<Self>) {
        if let Some((pointed, leads)) = &mut self.link
            && *pointed == word
        {
            *leads = true;
            cx.notify();
        }
    }

    fn linked(&self) -> Option<Range<usize>> {
        self.link
            .as_ref()
            .filter(|(_, leads)| *leads)
            .map(|(word, _)| word.clone())
    }

    /// Lights the word at the cursor, or else its line, fading out.
    pub fn flash(&mut self, cx: &mut Context<Self>) {
        let text = self.buffer.text();
        let mut range = completion::word_at(text, self.buffer.cursor());
        if range.is_empty() {
            range = self
                .buffer
                .line_range(self.buffer.line_of(self.buffer.cursor()));
        }
        self.flash = Some((range, Instant::now()));
        cx.notify();
    }

    /// What is lit and how strongly, from 1 down to nothing.
    fn lit(&self) -> Option<(Range<usize>, f32)> {
        let (range, since) = self.flash.as_ref()?;
        let left = 1. - since.elapsed().as_secs_f32() / FLASH.as_secs_f32();
        (left > 0.).then(|| (range.clone(), left))
    }

    fn before_cursor(&self, text: &str) -> bool {
        self.buffer.text()[..self.buffer.cursor()].ends_with(text)
    }

    /// Like `apply`, for what changes the text.
    fn mutate(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Buffer)) {
        if !self.read_only {
            self.apply(cx, edit);
        }
    }

    pub fn go_to(&mut self, row: usize, cx: &mut Context<Self>) {
        let row = row.min(self.line_count() - 1);
        self.apply(cx, |b| b.select(b.line_range(row)));
        // The line is read from its start, not from the end the selection leaves the cursor at.
        self.reveal_x = false;
        self.scroll_to_line(row, cx);
    }

    /// Selects the bytes `column` of `row` and brings them on screen.
    pub fn go_to_in(&mut self, row: usize, column: std::ops::Range<usize>, cx: &mut Context<Self>) {
        let row = row.min(self.line_count() - 1);
        self.apply(cx, |b| {
            let line = b.line_range(row);
            let at = |offset: usize| (line.start + offset).min(line.end);
            b.select(at(column.start)..at(column.end));
        });
        // A match far into a wrapped line is what must be seen, not where the line starts.
        self.scroll_to_screen(self.screen_of(self.buffer.selection().start), cx);
    }

    /// Scrolls so `row` sits a few rows below the top edge, read from its start.
    pub fn scroll_to_line(&mut self, row: usize, cx: &mut Context<Self>) {
        self.pan.set(Pan {
            offset: 0.,
            ..self.pan.get()
        });
        self.scroll_to_screen(self.first_screen(self.visual_row(row)), cx);
    }

    fn scroll_to_screen(&mut self, screen: usize, cx: &mut Context<Self>) {
        let (scroll, origin) = self.scrolling();
        let top = origin + self.row_height() * screen.saturating_sub(4) as f32;
        scroll.set_offset(point(scroll.offset().x, -top));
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

    /// The widest line number the number columns must fit, of either side.
    fn numbered_lines(&self) -> usize {
        let old = self.aligned().map_or(0, |d| d.old.lines.len());
        self.buffer.line_count().max(old)
    }

    /// Width of the column of old numbers a one-column comparison adds.
    fn old_numbers(&self) -> f32 {
        self.aligned()
            .filter(|d| !d.split)
            .map_or(0., |_| number_column(self.numbered_lines()))
    }

    /// Runs `edit`, then keeps the cursor on screen and repaints.
    fn apply(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Buffer)) {
        if self
            .touched
            .replace(Instant::now())
            .is_some_and(|at| at.elapsed() > TYPING_PAUSE)
        {
            self.buffer.end_run();
        }
        let before = (self.cover.is_some() && self.starts_value())
            .then(|| (self.line(), self.buffer.line_count()));
        edit(&mut self.buffer);
        let edited = hash_of(self.buffer.text()) != self.text_hash;
        // Moving inside the line being written leaves it as it is.
        if edited || self.writing != Some(self.line()) {
            self.follow_writing(before.filter(|_| edited));
        }
        self.marked = None;
        self.link = None;
        self.flash = None;
        self.dismiss();
        self.changed(cx);
        self.reveal_cursor();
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
            self.pointed = None;
            self.cover_again();
            if let Some(colors) = &self.colors {
                self.align = colors.align(&self.buffer);
            }
            cx.emit(TextChanged);
            self.remap();
        }
    }

    fn reveal_cursor(&mut self) {
        self.reveal_x = true;
        let height = self.laid.line_height;
        if height <= px(0.) {
            return;
        }
        let screen = self.screen_of(self.buffer.cursor());
        // The sideways scrollbar lies over the bottom row.
        let bar = if self.diff.is_none() && self.pan.get().max > 0. {
            zpx(scrollbar::WIDTH)
        } else {
            px(0.)
        };
        let (scroll, origin) = self.scrolling();
        let top = origin + height * screen as f32;
        let view = scroll.bounds().size.height - bar;
        let shown = -scroll.offset().y;
        let y = if top < shown {
            top
        } else if top + height > shown + view {
            top + height - view
        } else {
            return;
        };
        scroll.set_offset(point(scroll.offset().x, -y));
    }

    fn offset_at(&self, position: Point<Pixels>) -> usize {
        let (Some(bounds), true) = (self.laid.bounds, !self.laid.lines.is_empty()) else {
            return 0;
        };
        let visual = ((position.y - bounds.top()) / self.laid.line_height)
            .floor()
            .max(0.) as usize;
        // The last prepared piece of the pressed row at or above the pointer. The press may
        // also be on a row that holds no line: then the closest one.
        let (pressed, _) = self.row_at(visual);
        let places = &self.laid.places;
        let at = places
            .iter()
            .rposition(|p| p.row == pressed && p.screen <= visual)
            .or_else(|| (0..places.len()).min_by_key(|&i| places[i].screen.abs_diff(visual)))
            .unwrap_or(0);
        let line = &self.laid.lines[at];
        let mut within = line.closest_index_for_x(position.x - bounds.left());
        // The end of a wrapped piece is the start of the next screen row.
        if within == line.len() && !places[at].end {
            within = line.text.char_indices().next_back().map_or(0, |(i, _)| i);
        }
        self.laid.starts[at] + within
    }

    /// Whether `position` lies on a character, not on blank space or past a line's end.
    fn over_text(&self, position: Point<Pixels>) -> bool {
        let Some(bounds) = self.laid.bounds else {
            return false;
        };
        let visual = ((position.y - bounds.top()) / self.laid.line_height).floor();
        if visual < 0. {
            return false;
        }
        // Only a prepared row holds text: a comparison also has rows without a line.
        let Some(line) = self
            .laid
            .places
            .iter()
            .position(|p| p.screen == visual as usize)
            .and_then(|row| self.laid.lines.get(row))
        else {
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
        self.press_taken = true;
        let height = self.row_height();
        let visual_at = |top: Pixels| ((event.position.y - top) / height).floor().max(0.) as usize;
        if let Some(diff) = self.diff.as_ref().map(|d| d.aligned.clone()) {
            let top = self
                .old_column
                .or(self.gutter)
                .or(self.laid.bounds)
                .map(|b| b.top());
            let old = self.old_column.is_some_and(|b| b.contains(&event.position));
            if let Some(visual) = top.map(visual_at).map(|screen| self.row_at(screen).0) {
                if let Some(line) = diff.fold_at(visual) {
                    cx.emit(FoldClicked(line));
                    return;
                }
                // The old side and the removed rows hold no text: the cursor goes to the
                // closest line that stayed.
                if old || self.line_on(visual).is_none() {
                    window.focus(&self.focus, cx);
                    if let Some(line) = diff.nearest_line(visual) {
                        self.cursor_to(line, cx);
                    }
                    return;
                }
            }
        }
        if let Some(gutter) = self.gutter.filter(|g| g.contains(&event.position)) {
            let (row, _) = self.row_at(visual_at(gutter.top()));
            let row = self.line_on(row).unwrap_or(row);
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
        window.focus(&self.focus, cx);
        if self.read_only {
            cx.emit(Pressed(self.buffer.line_of(self.offset_at(event.position))));
        }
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
        // What was pressed is already on screen: the view does not move sideways.
        self.reveal_x = false;
        if (event.modifiers.control || event.modifiers.platform) && self.over_text(event.position) {
            cx.emit(DefinitionAsked(at));
        }
    }

    /// Where the text was painted and what of it is selected.
    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn text_at(&self) -> (Bounds<Pixels>, std::ops::Range<usize>) {
        (self.laid.bounds.expect("painted"), self.buffer.selection())
    }

    /// Something beside the text takes this press for itself.
    pub(super) fn claim_press(&mut self) {
        self.press_taken = true;
    }

    /// A press around the editor lands on the closest place of the text, unless the editor
    /// or a button had it first.
    pub(super) fn press_beside(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !std::mem::take(&mut self.press_taken) {
            self.on_mouse_down(event, window, cx);
            self.press_taken = false;
        }
    }

    /// Extends the selection of a press while the pointer is around the editor.
    pub(super) fn drag_beside(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if self.selecting {
            let at = self.offset_at(position);
            self.apply(cx, |b| b.select_to(at));
        }
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let held = event.modifiers.control || event.modifiers.platform;
        self.point_link(event.position, held, cx);
        if self.selecting {
            let at = self.offset_at(event.position);
            self.apply(cx, |b| b.select_to(at));
        }
        let over = (!self.selecting && self.over_text(event.position))
            .then(|| (self.offset_at(event.position), event.position));
        self.point_at(over, cx);
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }

    fn selected_text(&self) -> Option<String> {
        let range = self.buffer.selection();
        (!range.is_empty() && !self.secret).then(|| self.buffer.text()[range].to_string())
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
        if self.read_only {
            return;
        }
        let text = if self.single_line {
            text.lines().next().unwrap_or("")
        } else {
            text
        };
        let range = range_utf16
            .map(|r| self.range_from_utf16(&r))
            .or(self.marked.clone())
            .unwrap_or_else(|| self.buffer.selection());
        self.apply(cx, |b| b.type_over(range, text));
        let typed = text.chars().count() == 1 && text.chars().all(completion::is_word);
        if typed || text == "." || (text == ":" && self.before_cursor("::")) {
            self.suggest(false, cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        selected_utf16: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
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
        self.apply(cx, |b| b.type_over(range, text));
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
        let row = (0..self.laid.places.len()).rev().find(|&i| {
            self.laid.places[i].line == absolute && self.laid.starts[i] <= range.start
        })?;
        let line = self.laid.lines.get(row)?;
        let (from, to) = (
            line.x_for_index(range.start - self.laid.starts[row]),
            line.x_for_index((range.end - self.laid.starts[row]).min(line.len())),
        );
        let top = bounds.top() + self.laid.line_height * self.laid.places[row].screen as f32;
        Some(Bounds::new(
            point(bounds.left() + from - px(self.pan.get().offset), top),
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focus.is_focused(window) {
            self.cover_written();
        }
        self.remap();
        let me = cx.entity();
        let sideways = !self.single_line && self.wrap_at() == 0;
        // In a comparison the parent scrolls, so the editor is as tall as its rows.
        let embedded = self.diff.is_some();
        let bar = (!self.single_line && !embedded).then(|| {
            self.refresh_overview(cx);
            let editor = cx.entity();
            scrollbar::marked(
                "editor-bar",
                scrollbar::Scrolled::Area(self.scroll.clone()),
                Rc::new(move |height, track, apart, cx| {
                    editor.read(cx).overview_ticks(height, track, apart)
                }),
            )
        });
        let split = self.aligned().is_some_and(|d| d.split);
        let suggestions = self.suggestion_list(cx);
        let content = div()
            .id("editor")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|e, _: &Left, _, cx| e.apply(cx, |b| b.move_left(false))))
            .on_action(cx.listener(|e, _: &Right, _, cx| e.apply(cx, |b| b.move_right(false))))
            .on_action(cx.listener(|e, _: &Up, _, cx| {
                if !e.choose(false, cx) {
                    e.move_vertical(false, false, cx)
                }
            }))
            .on_action(cx.listener(|e, _: &Down, _, cx| {
                if !e.choose(true, cx) {
                    e.move_vertical(true, false, cx)
                }
            }))
            .on_action(cx.listener(|e, _: &Complete, _, cx| e.suggest(true, cx)))
            .on_action(cx.listener(|e, _: &Dismiss, _, cx| {
                if e.suggesting() {
                    e.dismiss();
                    cx.notify();
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|e, _: &SelectLeft, _, cx| e.apply(cx, |b| b.move_left(true))))
            .on_action(cx.listener(|e, _: &SelectRight, _, cx| e.apply(cx, |b| b.move_right(true))))
            .on_action(cx.listener(|e, _: &SelectUp, _, cx| e.move_vertical(false, true, cx)))
            .on_action(cx.listener(|e, _: &SelectDown, _, cx| e.move_vertical(true, true, cx)))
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
                e.mutate(cx, Buffer::delete_word_backward)
            }))
            .on_action(cx.listener(|e, _: &DeleteWordForward, _, cx| {
                e.mutate(cx, Buffer::delete_word_forward)
            }))
            .on_action(
                cx.listener(|e, _: &MoveLinesUp, _, cx| e.mutate(cx, |b| b.move_lines(true))),
            )
            .on_action(
                cx.listener(|e, _: &MoveLinesDown, _, cx| e.mutate(cx, |b| b.move_lines(false))),
            )
            .on_action(cx.listener(|e, _: &Home, _, cx| e.apply(cx, |b| b.move_home(false))))
            .on_action(cx.listener(|e, _: &End, _, cx| e.apply(cx, |b| b.move_end(false))))
            .on_action(cx.listener(|e, _: &SelectHome, _, cx| e.apply(cx, |b| b.move_home(true))))
            .on_action(cx.listener(|e, _: &SelectEnd, _, cx| e.apply(cx, |b| b.move_end(true))))
            .on_action(cx.listener(|e, _: &SelectAll, _, cx| e.apply(cx, Buffer::select_all)))
            .on_action(cx.listener(|e, _: &Backspace, _, cx| {
                let suggested = e.suggesting();
                e.mutate(cx, Buffer::delete_backward);
                if suggested {
                    e.suggest(false, cx);
                }
            }))
            .on_action(cx.listener(|e, _: &Delete, _, cx| e.mutate(cx, Buffer::delete_forward)))
            .on_action(cx.listener(|e, _: &Enter, _, cx| {
                if !e.single_line {
                    e.mutate(cx, |b| b.insert_typed("\n"))
                }
            }))
            .on_action(cx.listener(|e, _: &Tab, _, cx| {
                let chosen = e.suggestions.chosen;
                if !e.accept(chosen, cx) && !e.single_line {
                    e.mutate(cx, |b| b.insert(TAB))
                }
            }))
            .on_action(cx.listener(|e, _: &Undo, _, cx| e.undo(cx)))
            .on_action(cx.listener(|e, _: &Redo, _, cx| {
                e.mutate(cx, |b| {
                    b.redo();
                });
                e.cover_written();
            }))
            .on_action(cx.listener(|e, _: &Copy, _, cx| e.copy(cx)))
            .on_action(cx.listener(|e, _: &Cut, _, cx| e.cut(cx)))
            .on_action(cx.listener(|e, _: &Paste, _, cx| e.paste(cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_hover(cx.listener(|e, over: &bool, _, cx| {
                if !over {
                    if e.link.take().is_some() {
                        cx.notify();
                    }
                    e.point_at(None, cx);
                }
            }))
            .on_scroll(cx.listener(|e, _, _, cx| {
                e.link = None;
                e.point_at(None, cx)
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .children(suggestions)
            .when(self.linked().is_some(), |el| el.cursor_pointer())
            .w_full()
            .when(!embedded, |el| {
                el.h_full().overflow_y_scroll().track_scroll(&self.scroll)
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .w_full()
                    // Room for the sideways scrollbar under the last line.
                    .when(sideways, |el| el.pb(zpx(scrollbar::WIDTH)))
                    .on_scroll(cx.listener(|e, event, window, cx| {
                        if e.wheel(event, window) {
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }))
                    .when(split, |el| {
                        el.child(
                            div()
                                .w(relative(0.5))
                                .min_w_0()
                                .flex_none()
                                .overflow_hidden()
                                .child(OldColumn { editor: me.clone() }),
                        )
                    })
                    .when(!self.single_line && !self.bare, |el| {
                        el.child(GutterElement { editor: me.clone() })
                    })
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .when(!self.single_line && !self.bare, |el| el.pl(zpx(TEXT_GAP)))
                            .child(EditorElement { editor: me.clone() })
                            .when(sideways, |el| {
                                el.child(scrollbar::sideways(
                                    "editor-sideways",
                                    scrollbar::Scrolled::Pan(
                                        self.pan.clone(),
                                        Rc::new(move |to, cx| {
                                            me.update(cx, |e, cx| {
                                                e.pan_by(to as f32 - e.pan.get().offset);
                                                cx.notify();
                                            })
                                        }),
                                    ),
                                ))
                            }),
                    ),
            );
        div()
            .relative()
            .w_full()
            .when(!embedded, |el| el.h_full())
            .child(content)
            .children(bar)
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

/// The runs of `line` that fall in `part`, re-counted from its start.
fn slice_runs(runs: &[TextRun], part: &Range<usize>) -> Vec<TextRun> {
    let mut at = 0;
    runs.iter()
        .filter_map(|run| {
            let (start, end) = (at, at + run.len);
            at = end;
            let len = end.min(part.end).saturating_sub(start.max(part.start));
            (len > 0).then(|| TextRun { len, ..run.clone() })
        })
        .collect()
}

/// A wavy underline on one line, counted from 0: `from..to` in UTF-16 units of it.
#[derive(Debug, Clone, Copy)]
pub struct Squiggle {
    pub line: usize,
    pub from: usize,
    pub to: usize,
    pub color: u32,
}

/// The bytes of `line` a squiggle covers: at least one character, the last one when it
/// points past the end.
fn squiggle_bytes(line: &str, from: usize, to: usize) -> std::ops::Range<usize> {
    let byte = |units: usize| {
        let mut passed = 0;
        for (at, c) in line.char_indices() {
            if passed >= units {
                return at;
            }
            passed += c.len_utf16();
        }
        line.len()
    };
    let (mut start, mut end) = (byte(from), byte(to.max(from)));
    if start >= end {
        match line[start..].chars().next() {
            Some(c) => end = start + c.len_utf8(),
            None => start = line.char_indices().next_back().map_or(0, |(at, _)| at),
        }
    }
    start..end
}

/// `runs` with a wavy underline where `row` has a squiggle; the first one wins.
fn squiggled(runs: Vec<TextRun>, line: &str, row: usize, all: &[Squiggle]) -> Vec<TextRun> {
    let marks: Vec<_> = all
        .iter()
        .filter(|s| s.line == row)
        .map(|s| (squiggle_bytes(line, s.from, s.to), s.color))
        .collect();
    if marks.is_empty() {
        return runs;
    }
    let mut out = Vec::new();
    let mut start = 0;
    for run in runs {
        let end = start + run.len;
        let mut edges: Vec<usize> = marks
            .iter()
            .flat_map(|(range, _)| [range.start, range.end])
            .filter(|&at| at > start && at < end)
            .chain([end])
            .collect();
        edges.sort_unstable();
        edges.dedup();
        for edge in edges {
            let found = marks.iter().find(|(range, _)| range.contains(&start));
            out.push(TextRun {
                len: edge - start,
                underline: match found {
                    Some(&(_, color)) => Some(UnderlineStyle {
                        color: Some(rgb(color).into()),
                        thickness: zpx(1.),
                        wavy: true,
                    }),
                    None => run.underline,
                },
                ..run.clone()
            });
            start = edge;
        }
    }
    out
}

/// `text` in one color, at the size of the text being painted.
fn plain_line(text: &str, window: &mut Window) -> ShapedLine {
    let style = window.text_style();
    let size = style.font_size.to_pixels(window.rem_size());
    let run = TextRun {
        len: text.len(),
        font: style.font(),
        color: style.color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let runs = if text.is_empty() {
        Vec::new()
    } else {
        vec![run]
    };
    window
        .text_system()
        .shape_line(SharedString::from(text.to_string()), size, &runs, None)
}

struct Prepaint {
    shift: Pixels,
    backgrounds: Vec<PaintQuad>,
    lines: Vec<ShapedLine>,
    starts: Vec<usize>,
    places: Vec<Place>,
    /// Screen rows painted but not edited: removed lines and folds.
    ghosts: Vec<(usize, ShapedLine)>,
    selection: Vec<PaintQuad>,
    cursor: Option<PaintQuad>,
    line_height: Pixels,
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
        let rows = self.editor.read(cx).screen_rows();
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
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let text_system = window.text_system();
        let advance = text_system
            .advance(text_system.resolve_font(&style.font()), font_size, 'm')
            .map_or(f32::from(font_size) * 0.6, |a| f32::from(a.width));
        let width = f32::from(bounds.size.width);
        if self
            .editor
            .update(cx, |editor, _| editor.measure(width, advance, window))
        {
            // The sizes of this frame are already laid out: draw again.
            let editor = self.editor.entity_id();
            cx.defer(move |cx| cx.notify(editor));
        }
        let editor = self.editor.read(cx);
        let text = editor.buffer.text();
        let painted = editor.painted();
        let selection = editor.buffer.selection();
        let cursor = editor.buffer.cursor();
        let marked = editor.marked.clone();
        let columns = editor.wrap_at();
        let line_height = window.line_height();

        let screens = visible_rows(
            f32::from(window.content_mask().bounds.top() - bounds.top()),
            f32::from(window.content_mask().bounds.bottom() - bounds.top()),
            f32::from(line_height),
            editor.screen_rows(),
            ROW_MARGIN,
        );
        let rows = if screens.is_empty() {
            0..0
        } else {
            editor.row_at(screens.start).0..editor.row_at(screens.end - 1).0 + 1
        };
        let diff = editor.diff.as_ref().map(|d| d.aligned.clone());
        let (mut lines, mut starts) = (Vec::new(), Vec::new());
        let mut places = Vec::new();
        let mut ghosts = Vec::new();
        for visual in rows.clone() {
            let first = editor.first_screen(visual);
            let Some(row) = editor.line_on(visual) else {
                if let Some(diff) = &diff {
                    let shaped = ghost_row(editor, diff, visual, columns, window);
                    ghosts.extend(
                        (first..)
                            .zip(shaped)
                            .filter(|(screen, _)| screens.contains(screen)),
                    );
                }
                continue;
            };
            let range = editor.buffer.line_range(row);
            let (start, end) = (range.start, range.end);
            let line = &text[range.clone()];
            let painted = &painted[range];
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
                                thickness: zpx(1.),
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
            let runs = squiggled(runs, line, row, &editor.squiggles);
            let parts = wrap::segments(line, columns);
            let count = parts.len();
            for (at, part) in parts.into_iter().enumerate() {
                let screen = first + at;
                // A single-line field is always prepared: it shifts to its cursor.
                if !screens.contains(&screen) && !editor.single_line {
                    continue;
                }
                places.push(Place {
                    screen,
                    row: visual,
                    line: row,
                    end: at + 1 == count,
                });
                lines.push(window.text_system().shape_line(
                    SharedString::from(painted[part.clone()].to_string()),
                    font_size,
                    &slice_runs(&runs, &part),
                    None,
                ));
                starts.push(start + part.start);
            }
        }

        // Keep the insertion point visible even in a narrow search field.
        let mut bounds = bounds;
        let shift = if editor.single_line
            && let Some(line) = lines.first()
        {
            (line.x_for_index(cursor) + zpx(3.) - bounds.size.width).max(px(0.))
        } else {
            px(editor.pan.get().offset)
        };
        // Backgrounds cover the whole row, however far the text is scrolled.
        let row_bounds = bounds;
        bounds.origin.x -= shift;
        let band = |visual: usize, color: gpui::Rgba| {
            let top = line_height * editor.first_screen(visual) as f32;
            fill(
                Bounds::new(
                    point(row_bounds.left(), row_bounds.top() + top),
                    size(
                        row_bounds.size.width,
                        line_height * editor.screen_height(visual) as f32,
                    ),
                ),
                color,
            )
        };
        let mut backgrounds: Vec<PaintQuad> = rows
            .clone()
            .filter(|&v| {
                editor
                    .line_on(v)
                    .and_then(|line| editor.marks.get(line))
                    .and_then(Option::as_ref)
                    .is_some_and(|m| m.active)
            })
            .map(|v| band(v, gpui::rgb(theme::editor().current_line)))
            .collect();
        if let Some(diff) = &diff {
            backgrounds
                .extend(rows.filter_map(|v| diff.tint(v).map(|tint| band(v, tint_color(tint)))));
        }
        let mut quads = Vec::new();
        let mut caret = None;
        let link = editor.linked();
        let lit = editor.lit();
        let window_bytes = starts.first().zip(starts.last()).map(|(&first, &last)| {
            let line = |at| editor.buffer.line_range(editor.buffer.line_of(at));
            line(first).start..line(last).end
        });
        let matches = window_bytes.map(|window| editor.matches_in(window));
        for ((line, &start), place) in lines.iter().zip(&starts).zip(&places) {
            let end = start + line.len();
            let top = bounds.top() + line_height * place.screen as f32;
            if let Some((range, left)) = &lit
                && range.start < end
                && range.end > start
            {
                let from = line.x_for_index(range.start.max(start) - start);
                let to = line.x_for_index(range.end.min(end) - start);
                let mut color = rgb(ink::matched());
                color.a = *left;
                quads.push(fill(
                    Bounds::new(
                        point(bounds.left() + from, top),
                        size(to - from, line_height),
                    ),
                    color,
                ));
            }
            for (found, color) in matches.iter().flat_map(|m| m.iter()).zip(mark_colors()) {
                if found.is_empty() {
                    continue;
                }
                // A little more than what shows, for the characters cut by its sides.
                let view =
                    shift - line_height * 2. ..shift + row_bounds.size.width + line_height * 2.;
                let glyphs = line.runs.iter().flat_map(|run| &run.glyphs);
                let glyphs = glyphs.map(|glyph| (glyph.index, glyph.position.x));
                for span in lit_spans(found, start, glyphs, line.width, view) {
                    let mut color = rgb(color);
                    color.a = LIT;
                    quads.push(fill(
                        Bounds::new(
                            point(bounds.left() + span.start, top),
                            size(span.end - span.start, line_height),
                        ),
                        color,
                    ));
                }
            }
            if selection.start <= end && selection.end >= start {
                let (lo, hi) = (selection.start.max(start), selection.end.min(end));
                let spans_break = place.end && selection.end > end;
                if hi > lo || spans_break {
                    let right =
                        line.x_for_index(hi - start) + if spans_break { zpx(6.) } else { px(0.) };
                    quads.push(fill(
                        Bounds::new(
                            point(bounds.left() + line.x_for_index(lo - start), top),
                            size(right - line.x_for_index(lo - start), line_height),
                        ),
                        rgba(theme::editor().selection),
                    ));
                }
            }
            if let Some(link) = &link
                && link.start < end
                && link.end > start
            {
                let left = line.x_for_index(link.start.max(start) - start);
                let right = line.x_for_index(link.end.min(end) - start);
                quads.push(fill(
                    Bounds::new(
                        point(bounds.left() + left, top + line_height - zpx(2.)),
                        size(right - left, zpx(1.)),
                    ),
                    rgb(ink::text()),
                ));
            }
            if selection.is_empty()
                && cursor >= start
                && (cursor < end || place.end && cursor == end)
            {
                caret = Some(fill(
                    Bounds::new(
                        point(bounds.left() + line.x_for_index(cursor - start), top),
                        size(zpx(2.), line_height),
                    ),
                    gpui::rgb(theme::editor().cursor),
                ));
            }
        }
        Prepaint {
            shift,
            backgrounds,
            lines,
            starts,
            places,
            ghosts,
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
        if self.editor.read(cx).lit().is_some() {
            window.request_animation_frame();
        }
        // Ctrl may be pressed or let go with the pointer at rest.
        let editor = self.editor.clone();
        window.on_modifiers_changed(move |event, window, cx| {
            let held = event.modifiers.control || event.modifiers.platform;
            let at = window.mouse_position();
            let over = bounds.contains(&at);
            editor.update(cx, |e, cx| e.point_link(at, held && over, cx));
        });
        // Text scrolled sideways stays out of the gutter.
        let mask = gpui::ContentMask { bounds };
        let mut bounds = bounds;
        bounds.origin.x -= prepaint.shift;
        window.with_content_mask(Some(mask), |window| {
            for quad in prepaint.backgrounds.drain(..) {
                window.paint_quad(quad);
            }
            for quad in prepaint.selection.drain(..) {
                window.paint_quad(quad);
            }
            let edited = prepaint
                .lines
                .iter()
                .zip(&prepaint.places)
                .map(|(line, place)| (place.screen, line));
            let ghosts = prepaint.ghosts.iter().map(|(screen, line)| (*screen, line));
            for (screen, line) in edited.chain(ghosts) {
                let origin = point(
                    bounds.left(),
                    bounds.top() + prepaint.line_height * screen as f32,
                );
                line.paint(
                    origin,
                    prepaint.line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                )
                .ok();
            }
            if focus.is_focused(window)
                && let Some(caret) = prepaint.cursor.take()
            {
                window.paint_quad(caret);
            }
        });
        let laid = Laid {
            lines: std::mem::take(&mut prepaint.lines),
            starts: std::mem::take(&mut prepaint.starts),
            places: std::mem::take(&mut prepaint.places),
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
    /// The screen row. Only the first one of a wrapped line is numbered.
    row: usize,
    number: Option<ShapedLine>,
    /// The old file's number, in a one-column comparison.
    old: Option<ShapedLine>,
    tint: Option<Tint>,
    glyph: Option<ShapedLine>,
    active: bool,
}

struct GutterPrepaint {
    rows: Vec<GutterRow>,
    line_height: Pixels,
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
        let editor = self.editor.read(cx);
        let rows = editor.screen_rows();
        let mut style = Style::default();
        style.size.width = zpx(gutter_width(editor.numbered_lines()) + editor.old_numbers()).into();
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
        let line_height = window.line_height();
        let total = editor.screen_rows();
        let rows = visible_rows(
            f32::from(window.content_mask().bounds.top() - bounds.top()),
            f32::from(window.content_mask().bounds.bottom() - bounds.top()),
            f32::from(line_height),
            total,
            ROW_MARGIN,
        );
        let diff = editor.diff.as_ref().map(|d| d.aligned.clone());
        let one_column = diff.as_deref().is_some_and(|d| !d.split);
        let rows = rows
            .map(|screen| {
                let (row, sub) = editor.row_at(screen);
                let line = editor.line_on(row);
                let mark = line
                    .and_then(|line| editor.marks.get(line))
                    .and_then(Option::as_ref);
                let active = mark.is_some_and(|m| m.active);
                let color = if active {
                    on_row(ink::white(), None, true)
                } else {
                    theme::editor().line_number
                };
                let mut shaped = |n: usize| label(n.to_string().into(), 12., color, window);
                let numbered = sub == 0;
                let numbers = diff.as_deref().map(|d| d.numbers(row));
                let number = match numbers {
                    Some((_, new)) => new,
                    None => Some(row + 1),
                }
                .filter(|_| numbered)
                .map(&mut shaped);
                let old = numbers
                    .and_then(|(old, _)| old.filter(|_| one_column && numbered))
                    .map(&mut shaped);
                let tint = diff.as_deref().and_then(|d| d.tint(row));
                let sign = match tint {
                    Some(Tint::Added) => Some(("+", ink::green())),
                    Some(Tint::Removed) => Some(("−", ink::red())),
                    _ => None,
                };
                let glyph = mark
                    .map(|m| (m.glyph, m.color))
                    .or(sign)
                    .filter(|_| numbered)
                    .map(|(glyph, color)| {
                        label(glyph.into(), 13., on_row(color, tint, active), window)
                    });
                GutterRow {
                    row: screen,
                    number,
                    old,
                    tint,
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
        let editor = self.editor.read(cx);
        let old_width = zpx(editor.old_numbers());
        let numbers = old_width + zpx(number_column(editor.numbered_lines()));
        for line in &prepaint.rows {
            let top = bounds.top() + height * line.row as f32;
            // The color of a changed row starts at its number.
            if let Some(tint) = line.tint {
                window.paint_quad(fill(
                    Bounds::new(
                        point(bounds.left(), top),
                        size(bounds.size.width + zpx(TEXT_GAP), height),
                    ),
                    tint_color(tint),
                ));
            }
            if let Some(old) = &line.old {
                let x = bounds.left() + old_width - zpx(6.) - old.width;
                old.paint(point(x, top), height, TextAlign::Left, None, window, cx)
                    .ok();
            }
            if line.active {
                // The text area starts after a gap; the highlight crosses it.
                window.paint_quad(fill(
                    Bounds::new(
                        point(bounds.left(), top),
                        size(bounds.size.width + zpx(TEXT_GAP), height),
                    ),
                    gpui::rgb(theme::editor().current_line),
                ));
                window.paint_quad(fill(
                    Bounds::new(point(bounds.left(), top), size(zpx(2.), height)),
                    gpui::rgb(on_row(ink::white(), None, true)),
                ));
            }
            if let Some(number) = &line.number {
                let x = bounds.left() + numbers - zpx(6.) - number.width;
                number
                    .paint(point(x, top), height, TextAlign::Left, None, window, cx)
                    .ok();
            }
            if let Some(glyph) = &line.glyph {
                let x = bounds.left()
                    + numbers
                    + (zpx(theme::text_size(MARKER_COLUMN)) - glyph.width) / 2.;
                glyph
                    .paint(point(x, top), height, TextAlign::Left, None, window, cx)
                    .ok();
            }
        }
        self.editor
            .update(cx, |editor, _| editor.gutter = Some(bounds));
    }
}

/// A short text of one color, as the gutter and the comparison rows write them.
fn label(text: SharedString, size: f32, color: u32, window: &mut Window) -> ShapedLine {
    let run = TextRun {
        len: text.len(),
        font: window.text_style().font(),
        color: gpui::rgb(color).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(text, zpx(theme::text_size(size)), &[run], None)
}

/// An old line with its own syntax colors, one piece per screen row it takes.
fn old_line(
    editor: &Editor,
    diff: &Aligned,
    line: usize,
    columns: usize,
    window: &mut Window,
) -> Vec<ShapedLine> {
    let style = window.text_style();
    let text = diff.old.lines.get(line).cloned().unwrap_or_default();
    let covered = editor.old_painted().and_then(|lines| lines.get(line));
    let painted = covered.unwrap_or(&text);
    let run = TextRun {
        len: text.len(),
        font: style.font(),
        color: style.color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let runs = match diff.old.styles.get(line).filter(|_| editor.colored) {
        _ if text.is_empty() => Vec::new(),
        Some(highlights) => styled_runs(&text, highlights, &run),
        None => vec![run],
    };
    let size = style.font_size.to_pixels(window.rem_size());
    wrap::segments(&text, columns)
        .into_iter()
        .map(|part| {
            let piece = SharedString::from(painted[part.clone()].to_string());
            window
                .text_system()
                .shape_line(piece, size, &slice_runs(&runs, &part), None)
        })
        .collect()
}

fn fold_label(len: usize, window: &mut Window) -> ShapedLine {
    let text = crate::language::localize!("⋯ {len} líneas sin cambios", "⋯ {len} unchanged lines");
    label(text.into(), 12., on_row(ink::muted(), None, false), window)
}

/// What the document's column shows on a row without one of its lines.
fn ghost_row(
    editor: &Editor,
    diff: &Aligned,
    visual: usize,
    columns: usize,
    window: &mut Window,
) -> Vec<ShapedLine> {
    match diff.shown.get(visual) {
        Some(Shown::Fold { len, .. }) => vec![fold_label(*len, window)],
        Some(Shown::Row(row)) => row
            .old
            .filter(|_| !diff.split)
            .map_or_else(Vec::new, |old| old_line(editor, diff, old, columns, window)),
        None => Vec::new(),
    }
}

/// The old side of a two-column comparison: numbers, signs and text, never edited.
struct OldColumn {
    editor: Entity<Editor>,
}

struct OldPrepaint {
    quads: Vec<PaintQuad>,
    /// Numbers and signs, which stay put.
    numbers: Vec<(Point<Pixels>, ShapedLine)>,
    /// Position and text of the lines, scrolled sideways.
    texts: Vec<(Point<Pixels>, ShapedLine)>,
    /// Where the lines may be painted.
    text_area: Bounds<Pixels>,
    line_height: Pixels,
}

impl Element for OldColumn {
    type RequestLayoutState = ();
    type PrepaintState = OldPrepaint;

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
        let rows = self.editor.read(cx).screen_rows();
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
    ) -> OldPrepaint {
        let editor = self.editor.read(cx);
        let line_height = window.line_height();
        let mut prepaint = OldPrepaint {
            quads: Vec::new(),
            numbers: Vec::new(),
            texts: Vec::new(),
            text_area: bounds,
            line_height,
        };
        let Some(diff) = editor.diff.as_ref().map(|d| d.aligned.clone()) else {
            return prepaint;
        };
        let columns = editor.wrap_at();
        let numbers = zpx(number_column(editor.numbered_lines()));
        let text_left = bounds.left() + numbers + zpx(theme::text_size(MARKER_COLUMN) + TEXT_GAP);
        prepaint.text_area = Bounds::from_corners(
            point(text_left, bounds.top()),
            point(bounds.right().max(text_left), bounds.bottom()),
        );
        let text_x = text_left - px(editor.pan.get().offset);
        let screens = visible_rows(
            f32::from(window.content_mask().bounds.top() - bounds.top()),
            f32::from(window.content_mask().bounds.bottom() - bounds.top()),
            f32::from(line_height),
            editor.screen_rows(),
            ROW_MARGIN,
        );
        let mut visual = match screens.is_empty() {
            true => diff.shown.len(),
            false => editor.row_at(screens.start).0,
        };
        while visual < diff.shown.len() && editor.first_screen(visual) < screens.end {
            let first = editor.first_screen(visual);
            let top = bounds.top() + line_height * first as f32;
            let row = diff.shown[visual];
            if let Some(tint) = diff.old_tint(visual) {
                let height = line_height * editor.screen_height(visual) as f32;
                prepaint.quads.push(fill(
                    Bounds::new(point(bounds.left(), top), size(bounds.size.width, height)),
                    tint_color(tint),
                ));
            }
            visual += 1;
            let row = match row {
                Shown::Fold { len, .. } => {
                    let text = fold_label(len, window);
                    prepaint.texts.push((point(text_left, top), text));
                    continue;
                }
                Shown::Row(row) => row,
            };
            let Some(old) = row.old else {
                continue;
            };
            let number = label(
                (old + 1).to_string().into(),
                12.,
                theme::editor().line_number,
                window,
            );
            let x = bounds.left() + numbers - zpx(6.) - number.width;
            prepaint.numbers.push((point(x, top), number));
            if row.changed {
                let color = on_row(ink::red(), Some(Tint::Removed), false);
                let sign = label("−".into(), 13., color, window);
                let x = bounds.left()
                    + numbers
                    + (zpx(theme::text_size(MARKER_COLUMN)) - sign.width) / 2.;
                prepaint.numbers.push((point(x, top), sign));
            }
            for (at, text) in old_line(editor, &diff, old, columns, window)
                .into_iter()
                .enumerate()
            {
                let y = top + line_height * at as f32;
                prepaint.texts.push((point(text_x, y), text));
            }
        }
        prepaint
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepaint: &mut OldPrepaint,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            for quad in prepaint.quads.drain(..) {
                window.paint_quad(quad);
            }
            for (origin, text) in &prepaint.numbers {
                text.paint(
                    *origin,
                    prepaint.line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                )
                .ok();
            }
            let mask = gpui::ContentMask {
                bounds: prepaint.text_area,
            };
            window.with_content_mask(Some(mask), |window| {
                for (origin, text) in &prepaint.texts {
                    text.paint(
                        *origin,
                        prepaint.line_height,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    )
                    .ok();
                }
            });
        });
        self.editor
            .update(cx, |editor, _| editor.old_column = Some(bounds));
    }
}

#[cfg(test)]
mod tests {
    /// Runs `check` on an editor holding `text`, with lines wrapped at `columns` cells or,
    /// for 0, scrolled sideways.
    fn with_editor(
        text: &'static str,
        columns: usize,
        check: impl FnOnce(&mut super::Editor, &mut gpui::Context<super::Editor>) + 'static,
    ) {
        use gpui::AppContext;
        gpui_platform::headless().run(move |cx| {
            crate::ui::settings::set_wrapped(columns > 0);
            let editor = cx.new(|cx| super::Editor::new(text.into(), cx));
            editor.update(cx, |e, cx| {
                e.columns = columns;
                e.remap();
                check(e, cx);
            });
            crate::ui::settings::set_wrapped(false);
            // Quitting before the loop runs would be lost.
            cx.spawn(async move |cx| cx.update(|cx| cx.quit())).detach();
        });
    }

    #[test]
    fn only_a_message_box_keeps_an_image_mark_whole_even_after_it_is_cleared() {
        use gpui::AppContext;
        gpui_platform::headless().run(move |cx| {
            let message = cx.new(super::Editor::message_box);
            let plain = cx.new(super::Editor::text_box);
            for (editor, left) in [(message, ""), (plain, "[Image#1")] {
                editor.update(cx, |e, cx| {
                    e.clear_query(cx);
                    e.type_text("[Image#1]", cx);
                    e.mutate(cx, super::Buffer::delete_backward);
                    assert_eq!(e.text(), left);
                });
            }
            cx.spawn(async move |cx| cx.update(|cx| cx.quit())).detach();
        });
    }

    #[test]
    fn covered_values_are_painted_over_and_follow_the_text() {
        with_editor("KEY=secret # note\nOTHER=se", 0, |e, cx| {
            e.set_covered(true);
            assert_eq!(e.painted(), "KEY=****** # note\nOTHER=**");
            let end = e.text().len();
            e.buffer.set_cursor(end);
            e.type_text("x", cx);
            assert_eq!(e.painted(), "KEY=****** # note\nOTHER=***");
            assert_eq!(e.text(), "KEY=secret # note\nOTHER=sex");
            // The suggestions are words of the text: they would show the values.
            e.suggest(true, cx);
            assert!(!e.suggesting());
            e.set_covered(false);
            assert_eq!(e.painted(), e.text());
        });
    }

    #[test]
    fn a_new_value_is_seen_until_the_cursor_leaves_its_line() {
        with_editor("OLD=one\n", 0, |e, cx| {
            e.set_covered(true);
            let end = e.text().len();
            e.select_range(end..end, cx);
            for c in ["N", "=", "x", "y"] {
                e.type_text(c, cx);
            }
            assert_eq!(e.painted(), "OLD=***\nN=xy");
            // Moving inside the line changes nothing.
            e.apply(cx, |b| b.move_left(false));
            assert_eq!(e.painted(), "OLD=***\nN=xy");
            // A new line leaves it, and is written in turn.
            e.select_range(12..12, cx);
            e.type_text("\n", cx);
            e.type_text("M=z", cx);
            assert_eq!(e.painted(), "OLD=***\nN=**\nM=z");
            e.cursor_to(1, cx);
            assert_eq!(e.painted(), "OLD=***\nN=**\nM=*");
        });
    }

    #[test]
    fn a_value_that_was_there_is_not_seen_by_editing_near_it() {
        with_editor("A=one\nB=\nC=two", 0, |e, cx| {
            e.set_covered(true);
            // On the line, and typing in the value.
            e.select_range(5..5, cx);
            assert_eq!(e.painted(), "A=***\nB=\nC=***");
            e.type_text("x", cx);
            assert_eq!(e.painted(), "A=****\nB=\nC=***");
            // Joining an empty line to one that holds a value.
            e.select_range(9..9, cx);
            e.type_text("y", cx);
            assert_eq!(e.painted(), "A=****\nB=y\nC=***");
            e.mutate(cx, |b| b.select(9..11));
            e.type_text("", cx);
            assert_eq!(e.painted(), "A=****\nB=*****");
        });
        // Written over whole, it is a new value; undoing brings the old one back covered.
        with_editor("A=one", 0, |e, cx| {
            e.set_covered(true);
            e.select_range(2..5, cx);
            e.type_text("n", cx);
            assert_eq!(e.painted(), "A=n");
            e.undo(cx);
            assert_eq!((e.text(), e.painted()), ("A=one", "A=***"));
        });
    }

    #[test]
    fn the_old_side_of_a_comparison_is_covered_too() {
        with_editor("K=new", 0, |e, _| {
            use crate::ui::aligned::{Aligned, Side};
            let old = std::rc::Rc::new(Side {
                lines: vec!["K=old".into(), "# note".into()],
                styles: Vec::new(),
            });
            e.set_covered(true);
            e.set_diff(Some(super::Placed {
                aligned: std::rc::Rc::new(Aligned::new(&[], Vec::new(), true, old)),
                scroll: gpui::ScrollHandle::new(),
                top: gpui::px(0.),
                columns: 0,
            }));
            assert_eq!(e.old_painted().unwrap(), ["K=***", "# note"]);
            e.set_covered(false);
            assert!(e.old_painted().is_none());
        });
    }

    #[test]
    fn suggestions_are_walked_with_the_arrows_and_written_with_tab() {
        with_editor("total totals\nto", 0, |e, cx| {
            let end = e.text().len();
            e.buffer.set_cursor(end);
            e.suggest(false, cx);
            assert!(e.suggesting());
            assert!(e.choose(true, cx));
            assert!(e.accept(e.suggestions.chosen, cx));
            assert_eq!(e.text(), "total totals\ntotals");
            assert!(!e.suggesting());
        });
    }

    #[test]
    fn what_a_server_offers_goes_first_and_late_answers_are_dropped() {
        with_editor("total\nto", 0, |e, cx| {
            let end = e.text().len();
            e.buffer.set_cursor(end);
            e.suggest(false, cx);
            let request = e.suggestions.request;
            let offered = |label: &str| {
                vec![super::Completion {
                    label: label.into(),
                    insert: label.into(),
                    detail: None,
                }]
            };
            e.offer(request - 1, offered("tomb"), cx);
            e.offer(request, offered("to_owned"), cx);
            let labels: Vec<_> = e.suggestions.shown.iter().map(|c| &c.label).collect();
            assert_eq!(labels, ["to_owned", "total"]);
        });
    }

    #[test]
    fn a_jump_outside_the_viewport_is_brought_into_it_sideways() {
        use super::pan_to;
        // A match from 300 to 340 in a viewport 100 wide: both ends shown.
        assert_eq!(pan_to(0., 100., 10., 300., 340.), 250.);
        // Back to one on the left, with room before it.
        assert_eq!(pan_to(500., 100., 10., 40., 80.), 30.);
        // Already on screen: nothing moves.
        assert_eq!(pan_to(0., 100., 10., 20., 40.), 0.);
        // Wider than the viewport: the cursor wins.
        assert_eq!(pan_to(0., 100., 10., 20., 400.), 310.);
    }

    #[test]
    fn a_function_jump_is_read_from_its_start() {
        with_editor("x\nfn keyword() {}", 0, |e, cx| {
            e.pan.set(super::Pan {
                offset: 500.,
                max: 900.,
                view: 100.,
            });
            e.scroll_to_line(1, cx);
            assert_eq!(e.pan.get().offset, 0.);
        });
    }

    #[test]
    fn a_selected_match_is_revealed_and_a_gone_to_line_is_read_from_its_start() {
        with_editor("a long line with a match", 0, |e, cx| {
            e.go_to_in(0, 19..24, cx);
            assert!(e.reveal_x);
            assert_eq!(e.selection(), 19..24);
            e.pan.set(super::Pan {
                offset: 50.,
                max: 90.,
                view: 10.,
            });
            e.go_to(0, cx);
            assert!(!e.reveal_x);
            assert_eq!(e.pan.get().offset, 0.);
        });
    }

    #[test]
    fn the_same_search_is_not_done_twice_until_the_text_changes() {
        with_editor("one One\ntwo", 0, |e, cx| {
            let first = e.occurrences("one");
            assert_eq!(*first, [0..3, 4..7]);
            assert!(std::rc::Rc::ptr_eq(&first, &e.occurrences("one")));
            assert_eq!(e.occurrences("two").first(), Some(&(8..11)));
            e.type_text("one ", cx);
            assert_eq!(e.occurrences("one").len(), 3);
        });
    }

    #[test]
    fn matches_on_screen_are_lit_but_the_selection_and_covered_files_are_not() {
        with_editor("abc ABC abc\nabc x x\nabc", 0, |e, _| {
            e.buffer.select(0..3);
            // The third line is out of the window.
            let lit = e.matches_in(0..19);
            assert_eq!(*lit, [vec![], vec![], vec![8..11, 12..15]]);
            assert!(std::rc::Rc::ptr_eq(&lit, &e.matches_in(0..19)));
            e.set_searches(["x", "ABC"]);
            let lit = e.matches_in(0..19);
            assert_eq!(
                *lit,
                [
                    vec![16..17, 18..19],
                    vec![0..3, 4..7, 8..11, 12..15],
                    vec![]
                ]
            );
            e.set_covered(true);
            assert!(e.matches_in(0..19).iter().all(Vec::is_empty));
        });
    }

    #[test]
    fn a_selection_is_marked_unless_it_is_blank_covered_or_already_searched() {
        with_editor("KEY=abc\n  abc", 0, |e, cx| {
            assert_eq!(e.marked_fragment(), None);
            e.select_range(4..7, cx);
            assert_eq!(e.marked_fragment(), Some("abc"));
            e.set_searches(["", "ABC"]);
            assert_eq!(e.marked_fragment(), None);
            e.set_searches(["", ""]);
            e.set_covered(true);
            assert_eq!(e.marked_fragment(), None);
            e.set_covered(false);
            e.select_range(8..10, cx);
            assert_eq!(e.marked_fragment(), None);
        });
    }

    #[test]
    fn only_the_matches_in_sight_are_lit_however_many_a_line_has() {
        use super::{lit_spans, px};
        // A line of 1000 characters of 10 pixels that starts at byte 50, all of them found.
        let glyphs = || (0..1000).map(|i| (i, px(i as f32 * 10.)));
        let found: Vec<_> = (50..1050).map(|at| at..at + 1).collect();
        let lit = |found: &[_], view| lit_spans(found, 50, glyphs(), px(10000.), view);
        let spans = lit(&found, px(5000.)..px(5030.));
        assert_eq!(spans.len(), 4);
        assert_eq!(spans[0], px(5000.)..px(5010.));
        // The whole line, and one that ends with it.
        assert_eq!(lit(&found, px(0.)..px(20000.)).len(), 1000);
        assert_eq!(
            lit(std::slice::from_ref(&(1048..1050)), px(0.)..px(20000.)),
            [px(9980.)..px(10000.)]
        );
        // One that starts before what shows and ends after it; others are out of sight.
        assert_eq!(
            lit(&[0..60, 100..900], px(1000.)..px(1050.)),
            [px(1000.)..px(1050.)]
        );
        assert!(lit(&[0..50, 1050..1060], px(0.)..px(20000.)).is_empty());
        assert!(lit_spans(&found, 50, std::iter::empty(), px(0.), px(0.)..px(9.)).is_empty());
    }

    #[test]
    fn marks_follow_the_selection_and_the_searches_and_sit_on_their_wrapped_row() {
        use gpui::AppContext;
        let done = std::rc::Rc::new(std::cell::Cell::new(false));
        let seen = done.clone();
        gpui_platform::headless().run(move |cx| {
            crate::ui::settings::set_wrapped(true);
            let editor = cx.new(|cx| super::Editor::new("abcdefgh\nab\nx\nAB".into(), cx));
            editor.update(cx, |e, cx| {
                e.columns = 4;
                e.remap();
                e.set_searches(["x", "ab"]);
                e.refresh_overview(cx);
                e.select_range(9..11, cx);
                e.set_searches(["x", ""]);
                e.refresh_overview(cx);
                assert!(e.overview.lines.iter().all(Vec::is_empty));
            });
            cx.spawn(async move |cx| {
                let wait = super::SETTLE * 5;
                cx.background_executor().timer(wait).await;
                cx.update(|cx| {
                    editor.update(cx, |e, cx| {
                        assert_eq!(e.overview.lines, [vec![2], vec![], vec![0, 1]]);
                        // Five screen rows: the first line takes two of them.
                        let row = f32::from(e.row_height());
                        let ticks = e.overview_ticks(row * 5., 50., 2.);
                        let places: Vec<_> = ticks.into_iter().map(|t| t.1).collect();
                        assert_eq!(places, [vec![35.], vec![], vec![5., 25.]]);
                        // They would tell where a covered value is repeated.
                        e.set_covered(true);
                        e.refresh_overview(cx);
                        assert_eq!(e.overview.lines, [vec![2], vec![], vec![]]);
                        e.set_covered(false);
                        e.refresh_overview(cx);
                    });
                });
                cx.background_executor().timer(wait).await;
                cx.update(|cx| {
                    editor.update(cx, |e, cx| {
                        assert_eq!(e.overview.lines, [vec![2], vec![], vec![0, 1]]);
                        e.deselect(cx);
                        e.set_searches(["", ""]);
                        e.refresh_overview(cx);
                        assert!(e.overview.lines.iter().all(Vec::is_empty));
                    });
                    crate::ui::settings::set_wrapped(false);
                    seen.set(true);
                    cx.quit();
                });
            })
            .detach();
        });
        assert!(done.get());
    }

    #[test]
    fn the_marks_of_lines_an_edit_removed_are_not_drawn() {
        for columns in [0, 4] {
            with_editor("ab\nx\nab\nab", columns, |e, cx| {
                e.set_searches(["ab", ""]);
                e.overview.lines = [vec![0, 2, 3], vec![], vec![]];
                e.select_range(2..7, cx);
                e.mutate(cx, |b| b.insert(""));
                assert_eq!(e.text(), "ab\nab");
                let row = f32::from(e.row_height());
                let ticks = e.overview_ticks(row * 2., 20., 2.);
                assert_eq!(ticks[0].1, [5.]);
            });
        }
    }

    #[test]
    fn a_wrapped_line_takes_screen_rows_and_keeps_its_text() {
        with_editor("abcdefgh\nij", 3, |e, cx| {
            assert_eq!(e.screen_rows(), 4);
            // The second line is numbered once, on the screen row where it starts.
            assert_eq!((e.row_at(2), e.row_at(3)), ((0, 2), (1, 0)));
            e.move_vertical(true, false, cx);
            assert_eq!((e.selection(), e.screen_of(3)), (3..3, 1));
            assert_eq!(e.text(), "abcdefgh\nij");
        });
    }

    #[test]
    fn a_jump_scrolls_to_the_screen_row_of_a_match_inside_a_wrapped_line() {
        with_editor("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", 4, |e, cx| {
            e.go_to_in(0, 30..32, cx);
            // Screen row 7, shown four rows below the top.
            let below = e.row_height() * 3.;
            assert_eq!(e.scroll.offset().y, -below);
        });
    }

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

    use super::*;
    use pr00fview_core::domain::highlight::Span;

    #[test]
    fn only_a_change_the_parent_shows_is_emitted() {
        let events = Rc::new(Cell::new(0));
        let seen = Rc::new(RefCell::new(Vec::new()));
        let (counted, record) = (events.clone(), seen.clone());
        gpui_platform::headless().run(move |cx| {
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
                cx.update(|cx| cx.quit());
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
    fn windows_line_breaks_keep_the_colors() {
        let colors = colored("fn a\r\nx\r\n");
        let rows = shown(&colors, "fn a\r\nnew\r\nx\r\n");
        assert!(rows[0].as_ref().is_some_and(|h| h.len() == 1));
        assert!(rows[2].as_ref().is_some_and(|h| h.len() == 1));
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
        gpui_platform::headless().run(move |cx| {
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
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
        // cursor, selection, typed, cursor, typed, undo, undo, saved, typed, discarded, state
        assert_eq!(*seen.borrow(), [0, 0, 1, 1, 2, 3, 4, 4, 5, 6, 30]);
        assert!(summaries.get() > 0);
    }
}

#[cfg(test)]
mod squiggle_tests {
    #[test]
    fn a_squiggle_covers_characters_and_never_nothing() {
        let line = "é = ñame";
        let at = |from, to| &line[super::squiggle_bytes(line, from, to)];
        assert_eq!(at(4, 8), "ñame");
        assert_eq!(at(4, usize::MAX), "ñame");
        assert_eq!(at(0, 0), "é");
        assert_eq!(at(20, 20), "e");
        assert_eq!(super::squiggle_bytes("", 0, 1), 0..0);
    }
}
