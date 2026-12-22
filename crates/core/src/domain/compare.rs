//! Which lines of two texts face each other, what is folded away and which words changed.
//! Pure rules. The new side is the document an editor holds: its rows are presentation
//! only and never enter the text.
use std::{collections::BTreeSet, ops::Range};

/// Past this many edits the middle of a comparison is listed as replaced as a whole, so
/// that two unrelated large files stay cheap.
const MAX_EDITS: usize = 2000;

/// One visual row: the line of each side shown on it, counted from 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    pub old: Option<usize>,
    pub new: Option<usize>,
    pub changed: bool,
}

/// What a comparison shows on one visual row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    Row(Row),
    /// `len` unchanged rows left out, from row `start`.
    Fold {
        start: usize,
        len: usize,
    },
}

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Same,
    Removed,
    Added,
}

/// The lines of a side. A missing side is empty text and has none.
fn lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    // A carriage return alone does not make two lines different.
    text.split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect()
}

/// The shortest edit from `a` to `b` (Myers), trimmed of the common ends first.
fn steps<T: PartialEq>(a: &[T], b: &[T]) -> Vec<Step> {
    let head = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let tail = a[head..]
        .iter()
        .rev()
        .zip(b[head..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (a_mid, b_mid) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    let mut steps = vec![Step::Same; head];
    match shortest(a_mid, b_mid) {
        Some(middle) => steps.extend(middle),
        None => {
            steps.extend(vec![Step::Removed; a_mid.len()]);
            steps.extend(vec![Step::Added; b_mid.len()]);
        }
    }
    steps.extend(vec![Step::Same; tail]);
    steps
}

fn shortest<T: PartialEq>(a: &[T], b: &[T]) -> Option<Vec<Step>> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    if n == 0 || m == 0 {
        let mut steps = vec![Step::Removed; a.len()];
        steps.extend(vec![Step::Added; b.len()]);
        return Some(steps);
    }
    // `trace[d][k + d]` is how far into `a` the best path with `d` edits reaches on
    // diagonal `k`.
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let down = |prev: &[isize], d: isize, k: isize| {
        k == -d || (k != d && prev[(k - 1 + d - 1) as usize] < prev[(k + 1 + d - 1) as usize])
    };
    let max = (n + m).min(MAX_EDITS as isize);
    'search: for d in 0..=max {
        let mut now = vec![0; (2 * d + 1) as usize];
        for k in (-d..=d).step_by(2) {
            let mut x = match trace.last() {
                None => 0,
                Some(prev) if down(prev, d, k) => prev[(k + d) as usize],
                Some(prev) => prev[(k + d - 2) as usize] + 1,
            };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            now[(k + d) as usize] = x;
            if x >= n && y >= m {
                trace.push(now);
                break 'search;
            }
        }
        trace.push(now);
        if d == max {
            return None;
        }
    }
    let (mut x, mut y) = (n, m);
    let mut steps = Vec::new();
    for d in (1..trace.len() as isize).rev() {
        let prev = &trace[(d - 1) as usize];
        let k = x - y;
        let added = down(prev, d, k);
        let from_k = if added { k + 1 } else { k - 1 };
        let from_x = prev[(from_k + d - 1) as usize];
        let from_y = from_x - from_k;
        let (mid_x, mid_y) = if added {
            (from_x, from_y + 1)
        } else {
            (from_x + 1, from_y)
        };
        while x > mid_x && y > mid_y {
            steps.push(Step::Same);
            x -= 1;
            y -= 1;
        }
        steps.push(if added { Step::Added } else { Step::Removed });
        (x, y) = (from_x, from_y);
    }
    steps.extend(vec![Step::Same; x as usize]);
    steps.reverse();
    Some(steps)
}

/// Side-by-side rows. Within a block the removed and added lines face each other in order.
pub fn align(old: &str, new: &str) -> Vec<Row> {
    let (a, b) = (lines(old), lines(new));
    let mut rows = Vec::new();
    let (mut i, mut j) = (0, 0);
    let (mut removed, mut added) = (Vec::new(), Vec::new());
    let flush = |rows: &mut Vec<Row>, removed: &mut Vec<usize>, added: &mut Vec<usize>| {
        for at in 0..removed.len().max(added.len()) {
            rows.push(Row {
                old: removed.get(at).copied(),
                new: added.get(at).copied(),
                changed: true,
            });
        }
        removed.clear();
        added.clear();
    };
    for step in steps(&a, &b) {
        match step {
            Step::Removed => {
                removed.push(i);
                i += 1;
            }
            Step::Added => {
                added.push(j);
                j += 1;
            }
            Step::Same => {
                flush(&mut rows, &mut removed, &mut added);
                rows.push(Row {
                    old: Some(i),
                    new: Some(j),
                    changed: false,
                });
                i += 1;
                j += 1;
            }
        }
    }
    flush(&mut rows, &mut removed, &mut added);
    // An editor shows a first line even for an empty document.
    if b.is_empty() {
        rows.push(Row {
            old: None,
            new: Some(0),
            changed: false,
        });
    }
    rows
}

/// The same rows in one column: each block lists what it removed, then what it added.
pub fn unified(rows: &[Row]) -> Vec<Row> {
    let mut out = Vec::new();
    for block in rows.chunk_by(|a, b| a.changed == b.changed) {
        if !block[0].changed {
            out.extend_from_slice(block);
            continue;
        }
        out.extend(
            block
                .iter()
                .filter(|r| r.old.is_some())
                .map(|r| Row { new: None, ..*r }),
        );
        out.extend(
            block
                .iter()
                .filter(|r| r.new.is_some())
                .map(|r| Row { old: None, ..*r }),
        );
    }
    out
}

/// Added and removed lines.
pub fn counts(rows: &[Row]) -> (usize, usize) {
    let changed = || rows.iter().filter(|r| r.changed);
    (
        changed().filter(|r| r.new.is_some()).count(),
        changed().filter(|r| r.old.is_some()).count(),
    )
}

/// `rows` with the unchanged runs farther than `context` rows from any change left out,
/// except those holding one of the new lines in `expanded`.
pub fn fold(rows: &[Row], context: usize, expanded: &BTreeSet<usize>) -> Vec<Shown> {
    let mut near = vec![false; rows.len()];
    for (at, row) in rows.iter().enumerate() {
        if row.changed {
            let end = (at + context + 1).min(rows.len());
            near[at.saturating_sub(context)..end].fill(true);
        }
    }
    let mut out = Vec::new();
    let mut at = 0;
    let unchanged_text = !rows.iter().any(|r| r.changed);
    while at < rows.len() {
        let len = near[at..].iter().take_while(|near| !**near).count();
        let run = &rows[at..at + len];
        let open = run
            .iter()
            .any(|r| r.new.is_some_and(|n| expanded.contains(&n)));
        // Folding a single row would hide nothing worth a row of its own.
        if len > 1 && !open && !unchanged_text {
            out.push(Shown::Fold { start: at, len });
            at += len;
        } else {
            let take = len.max(1);
            out.extend(rows[at..at + take].iter().copied().map(Shown::Row));
            at += take;
        }
    }
    out
}

/// Keeps rows usable right after the new text went from `before` to `after`, until they are
/// computed again: untouched lines keep their partner and typed ones read as added.
pub fn follow(rows: &[Row], before: &str, after: &str) -> Vec<Row> {
    // Lines as an editor counts them: there is always one.
    let before: Vec<&str> = before.split('\n').collect();
    let after: Vec<&str> = after.split('\n').collect();
    let prefix = before
        .iter()
        .zip(&after)
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = before[prefix..]
        .iter()
        .rev()
        .zip(after[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let typed = (prefix..after.len() - suffix).map(|new| Row {
        old: None,
        new: Some(new),
        changed: true,
    });
    let mut typed = Some(typed);
    let mut out = Vec::new();
    for row in rows {
        match row.new {
            Some(new) if new >= before.len() - suffix => {
                out.extend(typed.take().into_iter().flatten());
                out.push(Row {
                    new: Some(new + after.len() - before.len()),
                    ..*row
                });
            }
            Some(new) if new >= prefix => {
                if row.old.is_some() {
                    out.push(Row {
                        new: None,
                        changed: true,
                        ..*row
                    });
                }
            }
            _ => out.push(*row),
        }
    }
    out.extend(typed.into_iter().flatten());
    out
}

/// The new line shown on row `at`, or else the closest one below it, then above it.
pub fn nearest_new(rows: &[Row], at: usize) -> Option<usize> {
    let at = at.min(rows.len());
    rows[at..]
        .iter()
        .find_map(|r| r.new)
        .or_else(|| rows[..at].iter().rev().find_map(|r| r.new))
}

/// Where the line `old` of the old side is in the new one, or the closest context.
pub fn line_in(rows: &[Row], old: usize) -> usize {
    rows.iter()
        .position(|r| r.old == Some(old))
        .and_then(|at| nearest_new(rows, at))
        .unwrap_or(0)
}

/// Words, runs of blanks and single signs, with where each one starts.
fn tokens(line: &str) -> Vec<(usize, &str)> {
    let class = |c: char| match c {
        c if c.is_alphanumeric() || c == '_' => 0,
        c if c.is_whitespace() => 1,
        _ => 2,
    };
    let mut out = Vec::new();
    let mut start = 0;
    let mut chars = line.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let next = chars.peek().map(|&(_, next)| class(next));
        if class(c) == 2 || next != Some(class(c)) {
            let end = at + c.len_utf8();
            out.push((start, &line[start..end]));
            start = end;
        }
    }
    out
}

/// The bytes of each line that are not in the other. Nothing for two lines that share no
/// word: their row color says it already.
pub fn word_changes(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let (a, b) = (tokens(old), tokens(new));
    let words = |t: &[(usize, &str)]| -> Vec<String> { t.iter().map(|t| t.1.into()).collect() };
    let (mut i, mut j, mut shared) = (0, 0, false);
    let (mut removed, mut added) = (Vec::<Range<usize>>::new(), Vec::<Range<usize>>::new());
    let mark = |ranges: &mut Vec<Range<usize>>, (at, text): (usize, &str)| {
        let end = at + text.len();
        match ranges.last_mut() {
            Some(last) if last.end == at => last.end = end,
            _ => ranges.push(at..end),
        }
    };
    for step in steps(&words(&a), &words(&b)) {
        match step {
            Step::Removed => {
                mark(&mut removed, a[i]);
                i += 1;
            }
            Step::Added => {
                mark(&mut added, b[j]);
                j += 1;
            }
            Step::Same => {
                shared |= a[i].1.chars().any(|c| c.is_alphanumeric());
                i += 1;
                j += 1;
            }
        }
    }
    if shared {
        (removed, added)
    } else {
        Default::default()
    }
}

/// Of sections stacked with these heights, the one at `offset` and how far into it.
pub fn section_at(heights: &[f32], offset: f32) -> (usize, f32) {
    let mut within = offset;
    let mut at = 0;
    while at + 1 < heights.len() && within >= heights[at] {
        within -= heights[at];
        at += 1;
    }
    (at, within)
}

/// The new line of the first change from row `from` on, or of the first change at all.
pub fn change_line(rows: &[Row], from: usize) -> usize {
    let from = from.min(rows.len());
    let changed = |at: &usize| rows[*at].changed;
    (from..rows.len())
        .find(changed)
        .or_else(|| (0..from).find(changed))
        .and_then(|at| nearest_new(rows, at))
        .unwrap_or(0)
}
