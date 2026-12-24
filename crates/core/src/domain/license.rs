//! License files in plain text, as the blocks of a page.
use super::markdown::{Block, Emphasis, Prose, Run};
use std::path::Path;

/// Lines are broken by hand at about this column, whatever a longer one says.
const MAX_COLUMNS: usize = 80;
/// A line that ends this much before it had to was ended on purpose.
const SLACK: usize = 12;
/// Text starting further than this is centered.
const CENTERED: usize = 12;

/// Whether a file is a license in plain text, by its name: `LICENSE`, `LICENSE-MIT`,
/// `COPYING.LESSER`. `LICENSE.md` is Markdown and `license.rs` is code.
pub fn is_license(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let name = name.to_ascii_lowercase();
    let rest = ["license", "licence", "copying", "unlicense"]
        .iter()
        .find_map(|known| name.strip_prefix(known));
    if !rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(['-', '_', '.'])) {
        return false;
    }
    // What follows the last dot may be the version of the license, or its name.
    name.rsplit_once('.').is_none_or(|(_, suffix)| {
        ["txt", "mit", "apache", "bsd", "gpl", "lgpl", "lesser"].contains(&suffix)
            || (!suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// The text with the lines of each paragraph joined, so that they fill the page.
pub fn blocks(text: &str) -> Vec<Block> {
    let text = text.trim_start_matches('\u{feff}');
    let columns = |line: &str| line.trim_end().chars().count();
    let width = text.lines().map(columns).max().unwrap_or(0);
    let width = width.min(MAX_COLUMNS);
    let mut out = Vec::new();
    let mut open = String::new();
    // Whether the line before was ended on purpose, but for the word that comes next.
    let mut before = (0, false);
    for line in text.lines() {
        let words = line.trim();
        if words.is_empty() || is_rule(words) {
            flush(&mut open, &mut out);
            if !words.is_empty() {
                out.push(Block::Rule);
            }
            continue;
        }
        let first = words.split_whitespace().next().unwrap_or_default();
        if is_marker(first) {
            flush(&mut open, &mut out);
        }
        if !open.is_empty() {
            let (end, centered) = before;
            let early = end + 1 + first.chars().count() + SLACK <= width;
            open.push(if early || centered { '\n' } else { ' ' });
        }
        open.push_str(words);
        let end = columns(line);
        before = (end, end - words.chars().count() > CENTERED);
    }
    flush(&mut open, &mut out);
    out
}

fn is_rule(words: &str) -> bool {
    words.len() >= 3 && words.chars().all(|c| "-=*_".contains(c))
}

/// Whether a line starting with `word` starts an item: `*`, `1.`, `(a)`, `b)`.
fn is_marker(word: &str) -> bool {
    if ["*", "-", "•"].contains(&word) {
        return true;
    }
    let short = |inside: &str, letters: bool| {
        (1..=3).contains(&inside.len())
            && (inside.bytes().all(|b| b.is_ascii_digit())
                || (letters && inside.bytes().all(|b| b.is_ascii_lowercase())))
    };
    match (word.strip_suffix(')'), word.strip_suffix('.')) {
        (Some(inside), _) => match inside.strip_prefix('(') {
            Some(inside) => short(inside, true),
            None => short(inside, inside.len() == 1),
        },
        (_, Some(inside)) => short(inside, false),
        _ => false,
    }
}

/// Closes the paragraph. The first line of the file is its title when it reads like one.
fn flush(open: &mut String, out: &mut Vec<Block>) {
    if open.is_empty() {
        return;
    }
    let text = std::mem::take(open);
    let (first, rest) = text.split_once('\n').unwrap_or((&text, ""));
    let title = out.is_empty()
        && first.chars().count() <= MAX_COLUMNS
        && !first.ends_with(['.', ',', ':', ';'])
        && !first.to_ascii_lowercase().starts_with("copyright");
    if !title {
        out.push(Block::Paragraph(linked(text)));
        return;
    }
    out.push(Block::Heading {
        level: 1,
        text: linked(first.to_owned()),
    });
    if !rest.is_empty() {
        out.push(Block::Paragraph(linked(rest.to_owned())));
    }
}

/// `text` with its web addresses as links.
fn linked(text: String) -> Prose {
    let mut prose = Prose::default();
    let mut at = 0;
    while let Some(found) = text[at..].find("http") {
        let start = at + found;
        let rest = &text[start..];
        let end = rest
            .find(|c: char| c.is_whitespace() || "<>()[]\"'`".contains(c))
            .unwrap_or(rest.len());
        let address = rest[..end].trim_end_matches(['.', ',', ';', ':']);
        let named = ["http://", "https://"]
            .iter()
            .any(|scheme| address.strip_prefix(scheme).is_some_and(|a| !a.is_empty()));
        if named {
            prose.runs.push(Run {
                range: start..start + address.len(),
                emphasis: Emphasis::default(),
                link: Some(prose.links.len()),
            });
            prose.links.push(address.to_owned());
        }
        at = start + end.max("http".len());
    }
    prose.text = text;
    prose
}
