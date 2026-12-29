//! Syntax colors of one text, kept across edits until the next recolor.
use super::*;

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
    pub(super) fn align(&self, buffer: &Buffer) -> Align {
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
    pub(super) fn row(&self, align: &Align, row: usize, line: &str) -> Option<Cow<'_, Highlights>> {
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
pub(super) fn styled_runs(line: &str, highlights: &Highlights, base: &TextRun) -> Vec<TextRun> {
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

pub(super) fn hash_of(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}
