//! What a click on a terminal line points at: a URL, or text that may be a path.
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pointed {
    Url(String),
    /// Only a candidate: whether it exists is for the caller to find out.
    Path {
        path: String,
        line: Option<usize>,
    },
}

/// The URL or path over `column` of a line given cell by cell, where `'\0'` is the second
/// half of a wide character.
pub fn pointed(cells: &[char], column: usize) -> Option<Pointed> {
    if !cells.get(column).is_some_and(inside) {
        return None;
    }
    let start = cells[..column]
        .iter()
        .rposition(|c| !inside(c))
        .map_or(0, |at| at + 1);
    read(&cells[start..word_end(cells, column)]).map(|(_, found)| found)
}

/// Every URL and possible path of a line, with the cells it takes, line number included.
pub fn links(cells: &[char]) -> Vec<(Range<usize>, Pointed)> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(skipped) = cells[at..].iter().position(inside) {
        let start = at + skipped;
        at = word_end(cells, start);
        if let Some((within, pointed)) = read(&cells[start..at]) {
            found.push((start + within.start..start + within.end, pointed));
        }
    }
    found
}

fn inside(c: &char) -> bool {
    !c.is_whitespace() && !"<>\"'`|".contains(*c)
}

fn word_end(cells: &[char], from: usize) -> usize {
    cells[from..]
        .iter()
        .position(|c| !inside(c))
        .map_or(cells.len(), |at| from + at)
}

/// What a word points at, and the cells of it that say so.
fn read(cells: &[char]) -> Option<(Range<usize>, Pointed)> {
    let word: String = cells.iter().filter(|c| **c != '\0').collect();
    // The cell of the character at a byte of the word; a wide one takes two.
    let cell = |byte: usize| {
        let before = word[..byte].chars().count();
        let mut starts = (0..cells.len()).filter(|&at| cells[at] != '\0');
        starts.nth(before).unwrap_or(cells.len())
    };
    let scheme = ["https://", "http://", "file://"]
        .iter()
        .filter_map(|s| word.find(s))
        .min();
    if let Some(at) = scheme {
        let url = trim_end(&word[at..]);
        return Some((cell(at)..cell(at + url.len()), Pointed::Url(url.into())));
    }
    // `--out=path` points at the path.
    let last = word.rsplit('=').next().unwrap_or_default();
    let opened = last.trim_start_matches(['(', '[', '{']);
    let start = word.len() - opened.len();
    let mut path = trim_end(opened);
    let end = start + path.len();
    let mut line = None;
    // `path:line` and `path:line:column`: the last number taken off is the line.
    while let Some((head, tail)) = path.rsplit_once(':')
        && let Ok(number) = tail.parse()
    {
        (path, line) = (head, Some(number));
    }
    (!path.is_empty()).then(|| {
        let path = path.into();
        (cell(start)..cell(end), Pointed::Path { path, line })
    })
}

/// Without the punctuation of the sentence around it. A bracket stays when it was opened
/// inside.
fn trim_end(mut word: &str) -> &str {
    while let Some(last) = word.chars().last() {
        let open = match last {
            ')' => '(',
            ']' => '[',
            '}' => '{',
            '.' | ',' | ';' | ':' | '!' | '?' => last,
            _ => break,
        };
        if open != last && word.matches(open).count() >= word.matches(last).count() {
            break;
        }
        word = &word[..word.len() - 1];
    }
    word
}
