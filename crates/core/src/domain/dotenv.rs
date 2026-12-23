//! `.env` files: which they are, and what of them may be read while their values are hidden.
//! Whatever is not surely a name or a comment is covered.
use std::{ops::Range, path::Path};

use super::diff::Kind;

/// Whether a file is `.env` or starts with `.env.`, such as `.env.local`.
pub fn is_dotenv(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name == ".env" || name.starts_with(".env."))
}

/// `text` with every value covered. Each character gives way to one as long in bytes, so any
/// offset into one text is the same place in the other.
pub fn mask(text: &str) -> String {
    cover_ranges(text, &values(text))
}

fn cover_ranges(text: &str, ranges: &[Range<usize>]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for range in ranges {
        out.push_str(&text[at..range.start]);
        out.extend(text[range.clone()].chars().map(cover));
        at = range.end;
    }
    out.push_str(&text[at..]);
    out
}

/// `mask` for lines cut from a file, such as the one a search found. What is above them is
/// not known, so a value may already be open: anything that may be part of it is covered.
pub fn mask_fragment(text: &str) -> String {
    cover_ranges(text, &fragment_values(text))
}

/// `mask` for the lines of a diff, without their signs. A gap starts another hunk, and a line
/// without a kind is in neither file: both are given back as they are.
pub fn mask_diff(lines: &[(Option<Kind>, &str)]) -> Vec<String> {
    let hunks = lines.split_inclusive(|(kind, _)| *kind == Some(Kind::Gap));
    hunks.flat_map(mask_hunk).collect()
}

/// Reads each file of the hunk on its own; a line in both is covered where either covers it.
fn mask_hunk(lines: &[(Option<Kind>, &str)]) -> Vec<String> {
    let mut out: Vec<String> = lines.iter().map(|(_, text)| (*text).to_owned()).collect();
    for side in [Kind::Removed, Kind::Added] {
        let within: Vec<usize> = (0..lines.len())
            .filter(|&at| [Some(side), Some(Kind::Context)].contains(&lines[at].0))
            .collect();
        let texts: Vec<_> = within.iter().map(|&at| lines[at].1).collect();
        let covered = mask_fragment(&texts.join("\n"));
        for (&at, covered) in within.iter().zip(covered.split('\n')) {
            let both = lines[at]
                .1
                .chars()
                .zip(out[at].chars().zip(covered.chars()));
            out[at] = both
                .map(|(own, (one, other))| if one == own { other } else { one })
                .collect();
        }
    }
    out
}

/// `mask` for a patch: its headers and the signs of each line stay. What Git writes after the
/// `@@` of a hunk is a line of the file, and is left out.
pub fn mask_patch(patch: &str) -> String {
    // The bare lines of a new file have no header.
    let mut header = ["diff ", "--- "].iter().any(|h| patch.starts_with(h));
    let mut parents = 1;
    let mut signs = Vec::new();
    let mut lines = Vec::new();
    for line in patch.split('\n') {
        header |= line.starts_with("diff ");
        if line.starts_with("@@") {
            header = false;
            let marks = line.len() - line.trim_start_matches('@').len();
            parents = marks - 1;
            let end = line[marks..].find(&line[..marks]);
            signs.push("");
            lines.push((
                Some(Kind::Gap),
                &line[..end.map_or(marks, |end| end + 2 * marks)],
            ));
            continue;
        }
        let signed = line
            .bytes()
            .take(parents)
            .take_while(|b| b"+- ".contains(b))
            .count();
        let (sign, text) = line.split_at(signed);
        let kind = match sign {
            _ if header || line.is_empty() || line.starts_with('\\') => None,
            _ if sign.contains('+') => Some(Kind::Added),
            _ if sign.contains('-') => Some(Kind::Removed),
            _ => Some(Kind::Context),
        };
        signs.push(if kind.is_some() { sign } else { "" });
        lines.push((kind, if kind.is_some() { text } else { line }));
    }
    let covered = mask_diff(&lines).into_iter().zip(signs);
    let covered: Vec<_> = covered
        .map(|(text, sign)| format!("{sign}{text}"))
        .collect();
    covered.join("\n")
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

/// `values` for lines whose start is not known: what is covered by reading them from outside a
/// value, or from inside one that a quote here may close.
fn fragment_values(text: &str) -> Vec<Range<usize>> {
    let mut found = outside_values(text);
    for quote in ['"', '\'', '`'] {
        let Some(close) = quote_after(text, 0, quote) else {
            continue;
        };
        let end = line_end(text, close);
        let rest = &text[close..end];
        if rest.trim().is_empty() || rest.trim_start().starts_with('#') {
            found.push(0..close);
            let below = (end + 1).min(text.len());
            let values = outside_values(&text[below..]).into_iter();
            found.extend(values.map(|r| r.start + below..r.end + below));
        }
    }
    found.sort_by_key(|range| range.start);
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(found.len());
    for range in found {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

/// `values`, and what only looks like a name or like the end of a value. In no order.
fn outside_values(text: &str) -> Vec<Range<usize>> {
    let mut found = values(text);
    let mut at = 0;
    while at < text.len() {
        let end = line_end(text, at);
        let line = &text[at..end];
        let trimmed = line.trim();
        let mut next = end;
        // What follows a value that opens and closes its quotes, or the whole line.
        let rest = match value_start(line) {
            _ if trimmed.starts_with('#') => trimmed,
            Some(within) => {
                let start = at + within;
                let close = match opening_quote(text, start) {
                    Some(quote) => quote_after(text, start + 1, quote),
                    None => Some(start),
                };
                next = line_end(text, close.unwrap_or(text.len()));
                close.map_or("", |close| text[close..next].trim())
            }
            None => trimmed,
        };
        if stray_quote(rest) {
            // It closes nothing opened here: all above it may be one value.
            found.push(0..next);
        } else if !trimmed.starts_with('#')
            && let Some((name, padding)) = trimmed.split_once('=')
            && padding.bytes().all(|b| b == b'=')
            && !(padding.is_empty() && bare_name(name.trim_end()))
        {
            // The padding of a key in Base64 reads like a name without a value.
            found.push(at..end);
        }
        at = next + 1;
    }
    found
}

/// Whether `rest` has a quote without its pair. One in a comment is an apostrophe unless it
/// ends the line.
fn stray_quote(rest: &str) -> bool {
    ['"', '\'', '`'].into_iter().any(|quote| {
        rest.matches(quote).count() % 2 == 1 && (!rest.starts_with('#') || rest.ends_with(quote))
    })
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

fn opening_quote(text: &str, start: usize) -> Option<char> {
    let first = text[start..].chars().next()?;
    matches!(first, '"' | '\'' | '`').then_some(first)
}

/// Past the first `quote` from `from` on that is not escaped.
fn quote_after(text: &str, from: usize, quote: char) -> Option<usize> {
    let mut escaped = false;
    let (within, _) = text[from..].char_indices().find(|&(_, c)| {
        let closes = c == quote && !escaped;
        escaped = c == '\\' && !escaped;
        closes
    })?;
    Some(from + within + 1)
}

/// Where the value starting at `start` ends: before the spaces and the comment after it.
fn value_end(text: &str, start: usize) -> usize {
    if let Some(quote) = opening_quote(text, start) {
        let Some(close) = quote_after(text, start + 1, quote) else {
            return text.len();
        };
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
