//! Soft wrapping: where a line breaks into screen rows, and which row shows what. It is
//! presentation only and never changes a text. Widths are counted in cells of a monospaced
//! font.
use super::compare::Shown;
use std::ops::Range;

/// Cells a tab takes, as the text is shaped.
const TAB_CELLS: usize = 4;

/// Cells `c` takes: wide East Asian characters and emoji two, combining marks none.
pub fn cells(c: char) -> usize {
    match u32::from(c) {
        0x09 => TAB_CELLS,
        0..0x20 | 0x7f..0xa0 => 0,
        // Combining marks, joiners and variation selectors.
        0x300..=0x36f | 0x1ab0..=0x1aff | 0x200b..=0x200f | 0x20d0..=0x20ff | 0xfe00..=0xfe0f => 0,
        0x1100..=0x115f
        | 0x2e80..=0x303e
        | 0x3041..=0x33ff
        | 0x3400..=0x4dbf
        | 0x4e00..=0x9fff
        | 0xa000..=0xa4cf
        | 0xac00..=0xd7a3
        | 0xf900..=0xfaff
        | 0xfe30..=0xfe4f
        | 0xff00..=0xff60
        | 0xffe0..=0xffe6
        | 0x1f300..=0x1f64f
        | 0x1f900..=0x1f9ff
        | 0x20000..=0x3fffd => 2,
        _ => 1,
    }
}

/// Cells `text` takes on one row.
pub fn width(text: &str) -> usize {
    text.chars().map(cells).sum()
}

/// The byte ranges of the screen rows of `line` in `columns` cells. A row ends after a
/// blank when it can, else wherever it is full. Zero `columns` means no wrapping.
pub fn segments(line: &str, columns: usize) -> Vec<Range<usize>> {
    let mut rows = Vec::new();
    let (mut start, mut used, mut blank) = (0, 0, None);
    for (at, c) in line.char_indices() {
        let size = cells(c);
        // One blank may hang past the edge: it shows nothing.
        let hangs = c.is_whitespace() && used <= columns;
        if columns > 0 && used + size > columns && !hangs && at > start {
            let cut = blank.filter(|&b| b > start).unwrap_or(at);
            rows.push(start..cut);
            (start, used, blank) = (cut, width(&line[cut..at]), None);
            if used + size > columns && at > start {
                rows.push(start..at);
                (start, used) = (at, 0);
            }
        }
        used += size;
        if c.is_whitespace() {
            blank = Some(at + c.len_utf8());
        }
    }
    rows.push(start..line.len());
    rows
}

/// The row of `segments` that shows `offset`: a break belongs to the row it starts.
pub fn segment_of(segments: &[Range<usize>], offset: usize) -> usize {
    segments
        .partition_point(|s| s.start <= offset)
        .saturating_sub(1)
}

/// The offset in row `segment` of `line` closest to `column` cells from its start. Only
/// the last row of a line holds the offset at its end.
pub fn offset_in(line: &str, segment: &Range<usize>, column: usize) -> usize {
    let mut used = 0;
    let mut last = segment.start;
    for (at, c) in line[segment.clone()].char_indices() {
        last = segment.start + at;
        used += cells(c);
        if used > column {
            return last;
        }
    }
    if segment.end == line.len() {
        segment.end
    } else {
        last
    }
}

/// Which screen rows each item of a list takes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rows {
    /// Screen rows before each item, then the total.
    starts: Vec<usize>,
}

impl Rows {
    pub fn new(heights: impl IntoIterator<Item = usize>) -> Self {
        let mut total = 0;
        let mut starts = vec![0];
        starts.extend(heights.into_iter().map(|height| {
            total += height.max(1);
            total
        }));
        Self { starts }
    }

    pub fn total(&self) -> usize {
        self.starts.last().copied().unwrap_or(0)
    }

    /// The first screen row of `item`.
    pub fn first(&self, item: usize) -> usize {
        self.starts.get(item).copied().unwrap_or(self.total())
    }

    pub fn height(&self, item: usize) -> usize {
        self.starts
            .get(item + 1)
            .map_or(1, |next| next - self.first(item))
    }

    /// The item on screen row `row`, and the row within it. Past the end is the last one.
    pub fn at(&self, row: usize) -> (usize, usize) {
        let items = self.starts.len().saturating_sub(1);
        let item = self.starts[..items]
            .partition_point(|&s| s <= row)
            .saturating_sub(1);
        let within = row.saturating_sub(self.first(item));
        (item, within.min(self.height(item) - 1))
    }
}

/// The screen rows of each row of a comparison. In two columns the facing lines take the
/// height of the taller one, so they stay level; a fold is one row.
pub fn comparison_rows<'a>(
    shown: &[Shown],
    split: bool,
    old: impl Fn(usize) -> &'a str,
    new: impl Fn(usize) -> &'a str,
    columns: usize,
) -> Rows {
    let tall = |line: &str| segments(line, columns).len();
    Rows::new(shown.iter().map(|slot| match *slot {
        Shown::Fold { .. } => 1,
        Shown::Row(row) => {
            let new = row.new.map(|n| tall(new(n)));
            let old = || row.old.map(|n| tall(old(n)));
            let height = if split {
                new.max(old())
            } else {
                new.or_else(old)
            };
            height.unwrap_or(1)
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::compare::Row;

    fn rows(line: &str, columns: usize) -> Vec<&str> {
        segments(line, columns)
            .into_iter()
            .map(|r| &line[r])
            .collect()
    }

    #[test]
    fn a_line_breaks_after_a_blank_or_where_the_row_is_full() {
        assert_eq!(rows("let a = 1;", 6), ["let a ", "= 1;"]);
        assert_eq!(rows("abcdefgh", 3), ["abc", "def", "gh"]);
        assert_eq!(rows("ab", 5), ["ab"]);
        assert_eq!(rows("", 5), [""]);
        assert_eq!(rows("abc", 0), ["abc"]);
        // A character wider than the whole row still gets a row.
        assert_eq!(rows("字字", 1), ["字", "字"]);
    }

    #[test]
    fn rows_are_measured_in_cells() {
        assert_eq!(width("a\tb字e\u{301}\r"), 1 + 4 + 1 + 2 + 1);
        assert_eq!(rows("字字字", 4), ["字字", "字"]);
    }

    #[test]
    fn a_break_belongs_to_the_row_it_starts() {
        let s = segments("abcdef", 3);
        assert_eq!([0, 2, 3, 6].map(|at| segment_of(&s, at)), [0, 0, 1, 1]);
        assert_eq!(offset_in("abcdef", &s[0], 9), 2);
        assert_eq!(offset_in("abcdef", &s[1], 9), 6);
        assert_eq!(offset_in("abcdef", &s[1], 1), 4);
    }

    #[test]
    fn items_are_found_by_the_screen_rows_they_take() {
        let rows = Rows::new([1, 3, 1]);
        assert_eq!(rows.total(), 5);
        assert_eq!([0, 1, 2, 3].map(|i| rows.first(i)), [0, 1, 4, 5]);
        assert_eq!(rows.height(1), 3);
        assert_eq!(
            [0, 3, 4, 9].map(|r| rows.at(r)),
            [(0, 0), (1, 2), (2, 0), (2, 0)]
        );
    }

    #[test]
    fn facing_lines_of_a_comparison_keep_one_height() {
        let row = |old, new| {
            Shown::Row(Row {
                old,
                new,
                changed: true,
            })
        };
        let (old, new) = (["abcdefg", "x"], ["a", "abcd"]);
        let of = |shown: &[Shown], split| {
            let rows = comparison_rows(shown, split, |i| old[i], |i| new[i], 3);
            (0..shown.len()).map(|i| rows.height(i)).collect::<Vec<_>>()
        };
        let split = [
            row(Some(0), Some(0)),
            row(Some(1), Some(1)),
            Shown::Fold { start: 0, len: 9 },
        ];
        assert_eq!(of(&split, true), [3, 2, 1]);
        // One column shows each line by itself.
        let one = [row(Some(0), None), row(None, Some(1))];
        assert_eq!(of(&one, false), [3, 2]);
    }
}
