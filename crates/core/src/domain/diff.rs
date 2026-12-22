//! Numbered lines of one file's unified diff. Pure rules.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Start of a hunk: lines are skipped before it.
    Gap,
    Context,
    Added,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub kind: Kind,
    /// Line number in the old file for removals, in the new one otherwise; 0 for a gap.
    pub number: usize,
    pub text: String,
}

/// The first line number of a `-7,3` or `+9` hunk range.
fn start(range: Option<&str>) -> usize {
    range
        .and_then(|r| r[1..].split(',').next())
        .and_then(|n| n.parse().ok())
        .unwrap_or(1)
}

/// Reads a `git diff` of one file, or the bare `+` lines of an untracked one.
pub fn parse(patch: &str) -> Vec<Line> {
    let mut header = patch.starts_with("diff ");
    let (mut old, mut new) = (1, 1);
    let mut lines = Vec::new();
    let mut push = |kind, number, text: &str| {
        lines.push(Line {
            kind,
            number,
            text: text.to_string(),
        })
    };
    for raw in patch.lines() {
        if let Some(ranges) = raw.strip_prefix("@@ ") {
            let mut ranges = ranges.split(' ');
            old = start(ranges.next());
            new = start(ranges.next());
            header = false;
            push(Kind::Gap, 0, "");
        } else if header {
        } else if let Some(text) = raw.strip_prefix('+') {
            push(Kind::Added, new, text);
            new += 1;
        } else if let Some(text) = raw.strip_prefix('-') {
            push(Kind::Removed, old, text);
            old += 1;
        } else if let Some(text) = raw.strip_prefix(' ') {
            push(Kind::Context, new, text);
            old += 1;
            new += 1;
        }
    }
    lines
}
