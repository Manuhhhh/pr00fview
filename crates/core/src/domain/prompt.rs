//! What a prompt is made of: its text, the `[Image#n]` marks of pasted images and the files
//! it takes along. Pure, so that taking queued messages back can be checked without a window.
use std::ops::Range;
use std::path::{Path, PathBuf};

/// A file to go with a prompt. A pasted image has a number and a mark in the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attached {
    pub number: Option<u32>,
    pub file: PathBuf,
}

const LIST: &str = "Attached files:\n";

pub fn mark(number: u32) -> String {
    format!("[Image#{number}]")
}

/// The mark that holds `offset` strictly inside, neither at its start nor at its end.
pub fn mark_around(text: &str, offset: usize) -> Option<Range<usize>> {
    let start = text.get(..offset)?.rfind('[')?;
    let number = text[start..].strip_prefix("[Image#")?;
    let digits = number.find(|c: char| !c.is_ascii_digit())?;
    if digits == 0 || !number[digits..].starts_with(']') {
        return None;
    }
    let end = start + "[Image#]".len() + digits;
    (start < offset && offset < end).then_some(start..end)
}

pub fn is_image(file: &Path) -> bool {
    let extension = file
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    [
        "png", "jpg", "jpeg", "webp", "gif", "svg", "bmp", "tiff", "ico", "pnm",
    ]
    .iter()
    .any(|known| extension.eq_ignore_ascii_case(known))
}

/// Whether `file` still goes with `text`: deleting the mark of an image leaves it out.
pub fn goes(attached: &Attached, text: &str) -> bool {
    attached.number.is_none_or(|n| text.contains(&mark(n)))
}

/// The prompt with the paths of its files, which the agent reads from there.
pub fn compose(text: &str, files: &[Attached]) -> String {
    let list: String = files
        .iter()
        .filter(|a| goes(a, text))
        .map(|a| match a.number {
            Some(n) => format!("\n- {} {}", mark(n), a.file.display()),
            None => format!("\n- {}", a.file.display()),
        })
        .collect();
    if list.is_empty() {
        return text.to_owned();
    }
    format!("{text}\n\nAttached files:{list}")
        .trim_start()
        .to_owned()
}

/// A composed prompt back as its text and its files.
pub fn split(message: &str) -> (&str, Vec<Attached>) {
    let at = match message.rfind(&format!("\n\n{LIST}")) {
        Some(at) => Some((at, at + 2 + LIST.len())),
        None => message.starts_with(LIST).then_some((0, LIST.len())),
    };
    let listed = at.and_then(|(end, from)| {
        let body = &message[..end];
        // Only what `compose` writes is read as a list; anything else stays as written.
        let ours = |a: &Attached| a.file.has_root() && goes(a, body);
        let files: Option<Vec<_>> = message[from..]
            .lines()
            .map(|line| listed(line).filter(ours))
            .collect();
        Some((body, files?))
    });
    listed.unwrap_or((message, Vec::new()))
}

fn listed(line: &str) -> Option<Attached> {
    let entry = line.strip_prefix("- ")?;
    let numbered = entry.strip_prefix("[Image#").and_then(|rest| {
        let (number, file) = rest.split_once("] ")?;
        Some((number.parse().ok()?, file))
    });
    Some(match numbered {
        Some((number, file)) => Attached {
            number: Some(number),
            file: file.into(),
        },
        None => Attached {
            number: None,
            file: entry.into(),
        },
    })
}

/// Queued messages and what is in the box, in that order, as one prompt still to be sent.
/// Images are numbered again so that no two share a mark.
pub fn merge(queued: &[String], draft: &str, held: &[Attached]) -> (String, Vec<Attached>) {
    let mut texts = Vec::new();
    let mut files: Vec<Attached> = Vec::new();
    let mut last = 0;
    let parts = queued
        .iter()
        .map(|message| split(message))
        .chain([(draft, held.to_vec())]);
    for (text, attached) in parts {
        let mut renamed = Vec::new();
        for mut one in attached {
            if !goes(&one, text) {
                continue;
            }
            if let Some(old) = one.number {
                last += 1;
                renamed.push((old, last));
                one.number = Some(last);
            } else if files.contains(&one) {
                continue;
            }
            files.push(one);
        }
        let text = renumber(text, &renamed);
        if !text.trim().is_empty() {
            texts.push(text);
        }
    }
    (texts.join("\n"), files)
}

/// Every mark renamed at once, so that 1→2 is not renamed again by 2→3.
fn renumber(text: &str, renamed: &[(u32, u32)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        match renamed
            .iter()
            .find(|(old, _)| rest.starts_with(&mark(*old)))
        {
            Some((old, new)) => {
                out.push_str(&mark(*new));
                rest = &rest[mark(*old).len()..];
            }
            None => {
                out.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(number: u32, file: &str) -> Attached {
        Attached {
            number: Some(number),
            file: file.into(),
        }
    }

    fn file(file: &str) -> Attached {
        Attached {
            number: None,
            file: file.into(),
        }
    }

    #[test]
    fn a_prompt_lists_only_the_images_still_marked_and_reads_back() {
        let files = [image(1, "/a.png"), image(2, "/b.png"), file("/c.txt")];
        let sent = compose("see [Image#2]", &files);
        assert_eq!(
            sent,
            "see [Image#2]\n\nAttached files:\n- [Image#2] /b.png\n- /c.txt"
        );
        assert_eq!(
            split(&sent),
            ("see [Image#2]", vec![image(2, "/b.png"), file("/c.txt")])
        );
        assert_eq!(compose("plain", &[]), "plain");
        assert_eq!(split("plain"), ("plain", vec![]));
        let alone = compose("", &[file("/c.txt")]);
        assert_eq!(split(&alone), ("", vec![file("/c.txt")]));
    }

    #[test]
    fn text_that_only_looks_like_a_list_stays_text() {
        for written in [
            "Attached files:\n- a\n- b",
            "see\n\nAttached files:\n- [Image#3] /x.png",
        ] {
            assert_eq!(split(written), (written, vec![]));
        }
    }

    #[test]
    fn queued_messages_and_the_draft_become_one_with_marks_of_their_own() {
        let queued = [
            compose("one [Image#1]", &[image(1, "/a.png")]),
            compose(
                "two [Image#1] [Image#2]",
                &[image(1, "/b.png"), image(2, "/c.png")],
            ),
        ];
        let (text, files) = merge(&queued, "draft [Image#1]", &[image(1, "/d.png")]);
        assert_eq!(
            text,
            "one [Image#1]\ntwo [Image#2] [Image#3]\ndraft [Image#4]"
        );
        let expected = [
            image(1, "/a.png"),
            image(2, "/b.png"),
            image(3, "/c.png"),
            image(4, "/d.png"),
        ];
        assert_eq!(files, expected);
        assert_eq!(merge(&["a".into()], "", &[]), ("a".into(), vec![]));
    }
}
