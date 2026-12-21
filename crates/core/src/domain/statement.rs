//! Whether a theorem's statement changed since the statements a reviewer accepted.
//!
//! This only says the text of a statement is no longer what was accepted. It never says the
//! theorem got weaker or stronger: that is a question about meaning, which text cannot answer.
//! Pure comparison; where the accepted statements are kept is up to an adapter.
use std::collections::{HashMap, HashSet};

use super::symbols::Theorem;

/// The statement with Lean comments removed and whitespace collapsed to single spaces.
///
/// A comment becomes one space, so it never glues two tokens together. `--` and `/-` inside a
/// string literal are text. A block comment that never closes is kept as written, so editing
/// it still shows up as a change instead of being hidden.
pub fn normalize_statement(statement: &str) -> String {
    let mut out = String::with_capacity(statement.len());
    let mut rest = statement;
    while let Some(c) = rest.chars().next() {
        if c == '"' {
            let len = string_len(rest);
            out.push_str(&rest[..len]);
            rest = &rest[len..];
        } else if rest.starts_with("--") {
            rest = rest.find('\n').map_or("", |i| &rest[i..]);
            out.push(' ');
        } else if rest.starts_with("/-") {
            match block_comment_len(rest) {
                Some(len) => {
                    rest = &rest[len..];
                    out.push(' ');
                }
                None => {
                    out.push_str(rest);
                    rest = "";
                }
            }
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Bytes of the string literal at the start of `text`, quotes included; all of `text` when it
/// never closes. `\"` does not end it.
fn string_len(text: &str) -> usize {
    let mut escaped = false;
    for (i, c) in text.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => return i + 1,
            _ => {}
        }
    }
    text.len()
}

/// Bytes of the (nestable) block comment at the start of `text`, or `None` when it never closes.
fn block_comment_len(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = 0;
    while i < text.len() {
        if text[i..].starts_with("/-") {
            depth += 1;
            i += 2;
        } else if text[i..].starts_with("-/") {
            depth -= 1;
            i += 2;
            if depth == 0 {
                return Some(i);
            }
        } else {
            i += text[i..].chars().next().map_or(1, char::len_utf8);
        }
    }
    None
}

/// What the accepted statements say about one current theorem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatementState {
    /// Nothing was accepted for this file. Not the same as unchanged.
    NoBaseline,
    Unchanged,
    Changed,
    /// No accepted theorem has this name.
    New,
    /// The name appears more than once, so no single statement can be compared.
    Ambiguous,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatementReport {
    /// One state per current theorem, in order.
    pub theorems: Vec<StatementState>,
    /// Accepted names that no current theorem has, once each, in baseline order. A rename shows
    /// up here plus a `New` theorem; it is not inferred.
    pub removed: Vec<String>,
}

/// The (name, normalized statement) pairs to accept for `theorems`.
pub fn snapshot(theorems: &[Theorem]) -> Vec<(String, String)> {
    theorems
        .iter()
        .map(|t| (t.name.clone(), normalize_statement(&t.statement)))
        .collect()
}

/// Compares `current` with the accepted `baseline`: `None` when nothing was accepted yet.
/// Names match exactly; a similar name is another theorem.
pub fn compare_statements(
    baseline: Option<&[(String, String)]>,
    current: &[Theorem],
) -> StatementReport {
    let Some(baseline) = baseline else {
        return StatementReport {
            theorems: vec![StatementState::NoBaseline; current.len()],
            removed: Vec::new(),
        };
    };
    let accepted = count_by_name(baseline.iter().map(|(name, _)| name.as_str()));
    let now = count_by_name(current.iter().map(|t| t.name.as_str()));
    let text: HashMap<&str, &str> = baseline
        .iter()
        .map(|(name, statement)| (name.as_str(), statement.as_str()))
        .collect();
    let theorems = current
        .iter()
        .map(|t| {
            let (before, here) = (
                accepted.get(t.name.as_str()).copied().unwrap_or(0),
                now[t.name.as_str()],
            );
            if before > 1 || here > 1 {
                StatementState::Ambiguous
            } else if before == 0 {
                StatementState::New
            } else if text[t.name.as_str()] == normalize_statement(&t.statement) {
                StatementState::Unchanged
            } else {
                StatementState::Changed
            }
        })
        .collect();
    let mut listed = HashSet::new();
    let removed = baseline
        .iter()
        .map(|(name, _)| name)
        .filter(|name| !now.contains_key(name.as_str()) && listed.insert(name.as_str()))
        .cloned()
        .collect();
    StatementReport { theorems, removed }
}

fn count_by_name<'a>(names: impl Iterator<Item = &'a str>) -> HashMap<&'a str, usize> {
    let mut counts = HashMap::new();
    for name in names {
        *counts.entry(name).or_insert(0) += 1;
    }
    counts
}

/// The baseline after accepting only `name`: its entry takes the text it has in `snapshot`
/// (in place when the baseline has it, at the end otherwise), or is dropped when the baseline
/// has it and `snapshot` no longer does. Every other entry stays as it was, in order. `None`
/// starts from nothing.
///
/// A name repeated in either side is ambiguous and a name in neither is unknown: both are
/// errors, because no single statement can be chosen.
pub fn accept_theorem(
    baseline: Option<&[(String, String)]>,
    snapshot: &[(String, String)],
    name: &str,
) -> Result<Vec<(String, String)>, String> {
    let baseline = baseline.unwrap_or(&[]);
    let before = baseline.iter().filter(|(n, _)| n == name).count();
    let now: Vec<&(String, String)> = snapshot.iter().filter(|(n, _)| n == name).collect();
    if before > 1 || now.len() > 1 {
        return Err(format!("{name} aparece más de una vez; no se puede elegir"));
    }
    if before == 0 && now.is_empty() {
        return Err(format!(
            "{name} no está en la base ni en los teoremas actuales"
        ));
    }
    let mut out: Vec<(String, String)> = Vec::with_capacity(baseline.len() + 1);
    for entry in baseline {
        if entry.0 != name {
            out.push(entry.clone());
        } else if let Some(new) = now.first() {
            out.push((*new).clone());
        }
    }
    if before == 0 {
        out.extend(now.into_iter().cloned());
    }
    Ok(out)
}

/// The baseline after taking `name` out: every other entry stays as it was, in order. Taking
/// out the last entry leaves an empty baseline (everything `New`), not "no baseline".
///
/// A name that is not in the baseline, or is repeated in it, is an error: no single entry
/// can be chosen. With no baseline there is nothing to take out.
pub fn revoke_theorem(
    baseline: Option<&[(String, String)]>,
    name: &str,
) -> Result<Vec<(String, String)>, String> {
    let baseline = baseline.ok_or_else(|| format!("{name} no está en la base"))?;
    match baseline.iter().filter(|(n, _)| n == name).count() {
        0 => Err(format!("{name} no está en la base")),
        1 => Ok(baseline
            .iter()
            .filter(|(n, _)| n != name)
            .cloned()
            .collect()),
        _ => Err(format!("{name} aparece más de una vez; no se puede elegir")),
    }
}
