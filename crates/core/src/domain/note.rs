//! Notes the user writes on lines of a diff, for an agent. A note follows the text it was
//! written on, never a guess, and says nothing about whether the code is right. Pure rules.
use super::{
    agent::clean,
    diff::Kind,
    dotenv::{is_dotenv, mask_fragment},
};
use std::{fmt::Write, path::Path};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Side {
    /// The file before the change.
    Old,
    New,
}

/// Lines chosen in a diff, as the file has them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    pub side: Side,
    /// Number of the first one on that side.
    pub first: usize,
    pub lines: Vec<String>,
}

/// Why no note can be written on a selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unpicked {
    Nothing,
    /// Lines that the diff leaves out are between the chosen ones.
    Skips,
}

/// The lines of one side among the chosen ones: the old side when only removed lines tell
/// them from the file, else the new one.
pub fn pick<'a>(
    chosen: impl IntoIterator<Item = (Kind, usize, &'a str)>,
) -> Result<Pick, Unpicked> {
    let all: Vec<_> = chosen.into_iter().collect();
    let is_line = |line: &(Kind, usize, &str)| line.0 != Kind::Gap;
    let from = all.iter().position(is_line).ok_or(Unpicked::Nothing)?;
    let to = all.iter().rposition(is_line).ok_or(Unpicked::Nothing)?;
    let all = &all[from..=to];
    if !all.iter().all(is_line) {
        return Err(Unpicked::Skips);
    }
    let has = |kind| all.iter().any(|line| line.0 == kind);
    let (side, other) = if has(Kind::Removed) && !has(Kind::Added) {
        (Side::Old, Kind::Added)
    } else {
        (Side::New, Kind::Removed)
    };
    let lines: Vec<_> = all.iter().filter(|line| line.0 != other).collect();
    // Unchanged lines carry their number in the new file: in the old one it is counted from
    // a removed line.
    let numbered = match side {
        Side::Old => lines.iter().position(|line| line.0 == Kind::Removed),
        Side::New => Some(0),
    };
    let first = numbered.and_then(|at| lines.get(at)?.1.checked_sub(at));
    Ok(Pick {
        side,
        first: first.ok_or(Unpicked::Nothing)?,
        lines: lines.iter().map(|line| line.2.to_owned()).collect(),
    })
}

/// Where a note was written, and the text there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anchor {
    /// Relative to the folder of the diff.
    pub file: String,
    pub side: Side,
    /// Number of its first line, the last one known when it is outdated.
    pub first: usize,
    /// The original text, with the values of a `.env` file covered.
    pub lines: Vec<String>,
    /// Its values are covered: it is a `.env` file, or was one before the change.
    pub covered: bool,
    /// Fingerprint of what is above it: the same one means the same place.
    pub above: u64,
    /// The text is no longer in the file, or is in several places.
    pub outdated: bool,
}

/// The lines of a file as a note keeps them. Covered as in a diff, which hides whatever may
/// be part of a value.
fn kept_lines(covered: bool, content: &str) -> Vec<String> {
    let covered = covered.then(|| mask_fragment(content));
    raw_lines(covered.as_deref().unwrap_or(content))
        .map(str::to_owned)
        .collect()
}

fn raw_lines(content: &str) -> impl Iterator<Item = &str> {
    content
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
}

/// FNV-1a: it is stored, so it must not change with the compiler.
fn fingerprint(lines: &[String]) -> u64 {
    let bytes = lines.iter().flat_map(|l| l.bytes().chain(*b"\n"));
    bytes.fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

impl Anchor {
    /// `None` when the lines are not there in `content`, the whole text of that side: the diff
    /// they were chosen in is from before. A `.env` file is `covered` whatever is said.
    pub fn place(file: &str, covered: bool, pick: &Pick, content: &str) -> Option<Self> {
        let start = pick.first.checked_sub(1)?;
        let end = start + pick.lines.len();
        let raw: Vec<_> = raw_lines(content).collect();
        if pick.lines.is_empty() || *raw.get(start..end)? != pick.lines {
            return None;
        }
        let covered = covered || is_dotenv(Path::new(file));
        let kept = kept_lines(covered, content);
        Some(Self {
            file: file.to_owned(),
            covered,
            side: pick.side,
            first: pick.first,
            lines: kept.get(start..end)?.to_vec(),
            above: fingerprint(&kept[..start]),
            outdated: false,
        })
    }

    pub fn last(&self) -> usize {
        self.first + self.lines.len().saturating_sub(1)
    }

    /// Looks for the text in what the file holds now; `None` when there is no file. A covered
    /// value changed for one of the same length is not noticed: the value is not kept.
    pub fn follow(&mut self, content: Option<&str>) {
        let now = content.map_or_else(Vec::new, |c| kept_lines(self.covered, c));
        let is_at = |at: usize| now.get(at..at + self.lines.len()) == Some(&self.lines[..]);
        let start = self.first.saturating_sub(1);
        if is_at(start) && fingerprint(&now[..start]) == self.above {
            self.outdated = false;
            return;
        }
        // Covered whole, any value of the same length looks like this one.
        let told_apart = !self.covered
            || (self.lines.iter()).any(|line| line.chars().any(char::is_alphanumeric));
        let mut places = (0..now.len()).filter(|at| is_at(*at));
        match (places.next(), places.next()) {
            (Some(only), None) if told_apart => {
                self.first = only + 1;
                self.above = fingerprint(&now[..only]);
                self.outdated = false;
            }
            _ => self.outdated = true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub id: u64,
    /// The commit or pull request it was written on; `None` for the working changes.
    pub source: Option<String>,
    pub anchor: Anchor,
    pub text: String,
    /// It was left in the prompt of an agent, which may not have read it.
    pub sent: bool,
}

/// What is left in the prompt of an agent: each note with its place, its fragment and its
/// text, without control characters, which could act on the program.
pub fn message(folder: &Path, notes: &[&Note]) -> String {
    let one_line = |text: &str| clean(text).replace('\n', " ");
    let mut notes = notes.to_vec();
    notes.sort_by_key(|n| {
        (
            &n.source,
            &n.anchor.file,
            n.anchor.first,
            n.anchor.side,
            n.id,
        )
    });
    let mut out = format!(
        "[Notes from the user on a diff, written in Pr00fview. Folder: {}]",
        one_line(&folder.to_string_lossy())
    );
    for Note {
        source,
        anchor,
        text,
        ..
    } in notes
    {
        let lines = if anchor.lines.len() == 1 {
            format!("line {}", anchor.first)
        } else {
            format!("lines {}-{}", anchor.first, anchor.last())
        };
        let before = match anchor.side {
            Side::Old => " before the change",
            Side::New => "",
        };
        let within = source
            .as_ref()
            .map_or_else(String::new, |s| format!(" in {}", one_line(s)));
        let since = if anchor.outdated {
            " when the note was written; it has changed since"
        } else {
            ""
        };
        let fragment = clean(&anchor.lines.join("\n"));
        // Longer than any fence inside.
        let ticks = fragment.split(|c| c != '`').map(str::len).max();
        let fence = "`".repeat((ticks.unwrap_or(0) + 1).max(3));
        let _ = write!(
            out,
            "\n\n{}, {lines}{before}{within}{since}:\n{fence}\n{fragment}\n{fence}\n{}",
            one_line(&anchor.file),
            clean(text)
        );
    }
    out
}
