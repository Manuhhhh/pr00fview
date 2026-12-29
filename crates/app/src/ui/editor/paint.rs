//! The elements that paint the editor: the text, the gutter and the old column of a comparison.
use super::*;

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

/// Rows shaped beyond each edge of the viewport, so small scrolls reveal prepared text.
const ROW_MARGIN: usize = 4;

/// Rows to prepare for a viewport `top..bottom` (relative to the first row's top), plus
/// `margin` rows on both sides. Always inside `0..total`; empty only when `total` is 0.
pub(super) fn visible_rows(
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

pub(super) struct EditorElement {
    pub(super) editor: Entity<Editor>,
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
pub(super) fn plain_line(text: &str, window: &mut Window) -> ShapedLine {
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

pub(super) struct Prepaint {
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
pub(super) struct GutterElement {
    pub(super) editor: Entity<Editor>,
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

pub(super) struct GutterPrepaint {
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
pub(super) struct OldColumn {
    pub(super) editor: Entity<Editor>,
}

pub(super) struct OldPrepaint {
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
