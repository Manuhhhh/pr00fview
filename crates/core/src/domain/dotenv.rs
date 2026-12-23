//! `.env` files: which they are, and what of them may be read while their values are hidden.
//! Whatever is not surely a name or a comment is covered.
use std::{ops::Range, path::Path};

/// Whether a file is `.env` or starts with `.env.`, such as `.env.local`.
pub fn is_dotenv(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name == ".env" || name.starts_with(".env."))
}

/// `text` with every value covered. Each character gives way to one as long in bytes, so any
/// offset into one text is the same place in the other.
pub fn mask(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for value in values(text) {
        out.push_str(&text[at..value.start]);
        out.extend(text[value.clone()].chars().map(cover));
        at = value.end;
    }
    out.push_str(&text[at..]);
    out
}

/// `mask` for a patch: its headers and the sign of each line stay.
pub fn mask_patch(patch: &str) -> String {
    let mut out = String::with_capacity(patch.len());
    let mut in_hunk = false;
    for line in patch.split_inclusive('\n') {
        if line.starts_with("@@") {
            in_hunk = true;
        } else if line.starts_with("diff ") {
            in_hunk = false;
        }
        match line.chars().next() {
            Some(sign @ ('+' | '-' | ' ')) if in_hunk => {
                out.push(sign);
                out.push_str(&mask(&line[1..]));
            }
            _ => out.push_str(line),
        }
    }
    out
}

fn cover(c: char) -> char {
    match (c, c.len_utf8()) {
        ('\n' | '\r', _) => c,
        (_, 1) => '*',
        (_, 2) => '·',
        (_, 3) => '•',
        _ => '🔒',
    }
}

/// The bytes of every value, quotes included, in order.
fn values(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let end = line_end(text, at);
        let line = &text[at..end];
        let trimmed = line.trim();
        if !trimmed.is_empty() && !trimmed.starts_with('#') {
            let (start, close) = match value_start(line) {
                Some(within) => (at + within, value_end(text, at + within)),
                None if bare_name(trimmed) => (end, end),
                None => (at, end),
            };
            if start < close {
                found.push(start..close);
            }
            at = line_end(text, close);
        } else {
            at = end;
        }
        // Past the line break.
        at += 1;
    }
    found
}

fn line_end(text: &str, from: usize) -> usize {
    text[from..].find('\n').map_or(text.len(), |n| from + n)
}

/// Where the value starts in `NAME=value`, `export NAME=value` or `NAME: value`.
fn value_start(line: &str) -> Option<usize> {
    let separator = line.find(['=', ':'])?;
    let name = line[..separator].trim();
    let name = name.strip_prefix("export ").unwrap_or(name).trim_start();
    let mut chars = name.chars();
    let named = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    let rest = &line[separator + 1..];
    named.then(|| line.len() - rest.trim_start().len())
}

/// A name still without its value, as while it is typed.
fn bare_name(line: &str) -> bool {
    let name = line.strip_prefix("export ").unwrap_or(line).trim_start();
    name.starts_with(|c: char| c.is_ascii_uppercase() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// Where the value starting at `start` ends: before the spaces and the comment after it.
fn value_end(text: &str, start: usize) -> usize {
    let quote = text[start..].chars().next();
    if let Some(quote @ ('"' | '\'' | '`')) = quote {
        let mut escaped = false;
        let closing = text[start + 1..].char_indices().find(|&(_, c)| {
            let closes = c == quote && !escaped;
            escaped = c == '\\' && !escaped;
            closes
        });
        let Some((within, _)) = closing else {
            return text.len();
        };
        let close = start + 1 + within + 1;
        let end = line_end(text, close);
        let rest = text[close..end].trim();
        return if rest.is_empty() || rest.starts_with('#') {
            close
        } else {
            end
        };
    }
    let end = line_end(text, start);
    let value = &text[start..end];
    let comment = value.char_indices().find(|&(at, c)| {
        // At the very start the spaces before it were taken by the separator.
        let spaced = text[..start + at].ends_with(char::is_whitespace);
        c == '#' && spaced
    });
    let kept = match comment {
        Some((at, _)) if !value[..at].contains(['"', '\'', '`']) => &value[..at],
        _ => value,
    };
    start + kept.trim_end().len()
}
