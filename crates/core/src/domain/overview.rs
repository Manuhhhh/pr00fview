//! Where a searched text appears in a long one, to be marked along its scrollbar. Pure.
use super::buffer::occurrences;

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
