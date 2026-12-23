//! What a click on a terminal line points at: a URL, or text that may be a path.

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
    let inside = |c: &char| !c.is_whitespace() && !"<>\"'`|".contains(*c);
    if !cells.get(column).is_some_and(inside) {
        return None;
    }
    let start = cells[..column]
        .iter()
        .rposition(|c| !inside(c))
        .map_or(0, |at| at + 1);
    let end = cells[column..]
        .iter()
        .position(|c| !inside(c))
        .map_or(cells.len(), |at| column + at);
    let word: String = cells[start..end].iter().filter(|c| **c != '\0').collect();
    let scheme = ["https://", "http://", "file://"]
        .iter()
        .filter_map(|s| word.find(s))
        .min();
    if let Some(at) = scheme {
        return Some(Pointed::Url(trim_end(&word[at..]).into()));
    }
    // `--out=path` points at the path.
    let word = word.rsplit('=').next().unwrap_or_default();
    let mut path = trim_end(word.trim_start_matches(['(', '[', '{']));
    let mut line = None;
    // `path:line` and `path:line:column`: the last number taken off is the line.
    while let Some((head, tail)) = path.rsplit_once(':')
        && let Ok(number) = tail.parse()
    {
        (path, line) = (head, Some(number));
    }
    (!path.is_empty()).then(|| Pointed::Path {
        path: path.into(),
        line,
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
