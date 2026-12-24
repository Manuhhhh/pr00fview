//! Where a searched text appears in a long one, to be marked along its scrollbar. Pure.
use super::buffer::occurrences;
use std::ops::Range;

/// A longer fragment is not looked for: it is a whole piece of the file, not a word of it.
const LONGEST: usize = 2_000;

/// The lines holding the bytes at `starts`, each once. `starts` go in order.
fn lines_at(text: &str, starts: impl IntoIterator<Item = usize>) -> Vec<usize> {
    let (mut line, mut read) = (0, 0);
    let mut lines = Vec::new();
    for start in starts {
        let passed = &text.as_bytes()[read..start];
        line += passed.iter().filter(|byte| **byte == b'\n').count();
        read = start;
        if lines.last() != Some(&line) {
            lines.push(line);
        }
    }
    lines
}

/// Whether a selected `fragment` is worth looking for in the rest of the text.
pub fn searchable(fragment: &str) -> bool {
    fragment.len() <= LONGEST && !fragment.trim().is_empty()
}

/// The lines where `fragment` starts, exactly as it is written.
pub fn lines_of_fragment(text: &str, fragment: &str) -> Vec<usize> {
    if !searchable(fragment) {
        return Vec::new();
    }
    lines_at(text, text.match_indices(fragment).map(|(at, _)| at))
}

/// The lines where a search for `query` finds something, ignoring case.
pub fn lines_of_search(text: &str, query: &str) -> Vec<usize> {
    lines_at(text, occurrences(text, query).into_iter().map(|m| m.start))
}

/// Where `fragment` appears, exactly as written, among the bytes of `window`: also when only
/// a part of it falls inside.
pub fn fragments_in(text: &str, window: Range<usize>, fragment: &str) -> Vec<Range<usize>> {
    if !searchable(fragment) {
        return Vec::new();
    }
    // One of a single line cannot start before the window, which holds whole lines.
    let (mut from, mut to) = (window.start, window.end);
    if fragment.contains('\n') {
        from = text.floor_char_boundary(from.saturating_sub(fragment.len()));
        to = text.ceil_char_boundary((to + fragment.len()).min(text.len()));
    }
    text[from..to]
        .match_indices(fragment)
        .map(|(at, found)| from + at..from + at + found.len())
        .filter(|found| found.start < window.end && found.end > window.start)
        .collect()
}

/// Where a search for `query` finds something among the bytes of `window`, ignoring case.
pub fn searches_in(text: &str, window: Range<usize>, query: &str) -> Vec<Range<usize>> {
    occurrences(&text[window.clone()], query)
        .into_iter()
        .map(|found| window.start + found.start..window.start + found.end)
        .collect()
}

/// Where to draw the marks of `lines`, in order, along a track: `place` gives the middle of a
/// line on it. Marks closer than `apart` are drawn once, so there are never more than fit,
/// and the lines between them are not even visited.
pub fn ticks(lines: &[usize], apart: f32, place: impl Fn(usize) -> f32) -> Vec<f32> {
    let mut ticks = Vec::new();
    let mut rest = lines;
    while let Some(line) = rest.first() {
        let at = place(*line);
        ticks.push(at);
        let near = rest.partition_point(|line| place(*line) < at + apart);
        rest = &rest[near.max(1)..];
    }
    ticks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fragment_is_found_as_written_and_each_line_counts_once() {
        let text = "let a = b;\r\nlet A = a;\n\nñ a a\nlet a";
        assert_eq!(lines_of_fragment(text, "let a"), [0, 4]);
        assert_eq!(lines_of_fragment(text, "a a"), [3]);
        assert_eq!(lines_of_fragment(text, ";\n\nñ"), [1]);
        assert!(lines_of_fragment(text, "zz").is_empty());
    }

    #[test]
    fn blank_and_very_long_fragments_are_not_looked_for() {
        assert!(lines_of_fragment("a b\n  c", " ").is_empty());
        assert!(lines_of_fragment("a", "").is_empty());
        let long = "x".repeat(LONGEST + 1);
        assert!(lines_of_fragment(&long, &long).is_empty());
    }

    #[test]
    fn only_what_shows_in_the_window_is_found_with_its_place_in_the_text() {
        let text = "ab\nab AB\nñab\nab";
        assert!(fragments_in(text, 3..8, "ab").iter().eq([&(3..5)]));
        assert_eq!(searches_in(text, 3..8, "ab"), [3..5, 6..8]);
        // One of two lines shows its second half.
        assert!(fragments_in(text, 9..13, "AB\nñ").iter().eq([&(6..11)]));
        assert!(fragments_in(text, 9..13, "ab\nab").iter().eq([&(11..16)]));
        assert!(fragments_in(text, 0..2, "AB\nñ").is_empty());
        assert!(fragments_in(text, 0..2, " ").is_empty());
    }

    #[test]
    fn a_search_ignores_case() {
        assert_eq!(lines_of_search("Foo\nbar\nfOO foo", "foo"), [0, 2]);
        assert!(lines_of_search("Foo", "").is_empty());
    }

    #[test]
    fn marks_that_would_touch_are_drawn_once_without_visiting_every_line() {
        assert_eq!(ticks(&[0, 1, 2, 9], 3., |l| l as f32), [0., 9.]);
        assert!(ticks(&[], 3., |l| l as f32).is_empty());
        let lines: Vec<usize> = (0..1_000_000).collect();
        let visited = std::cell::Cell::new(0);
        let drawn = ticks(&lines, 2., |line| {
            visited.set(visited.get() + 1);
            line as f32 / 1000.
        });
        assert_eq!(drawn.len(), 500);
        assert!(visited.get() < 20_000, "{}", visited.get());
    }
}
