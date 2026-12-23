//! What can be offered while typing, and where a name is declared, read from the text alone.
//! A language server knows more; this is what works without one.

use std::{collections::BTreeSet, ops::Range};

/// One suggestion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    pub label: String,
    /// What replaces the word being typed.
    pub insert: String,
    pub detail: Option<String>,
}

const MAX_WORDS: usize = 200;
/// Words that declare the name after them, across common languages.
const DECLARE: [&str; 22] = [
    "fn",
    "let",
    "const",
    "static",
    "struct",
    "enum",
    "trait",
    "type",
    "mod",
    "def",
    "theorem",
    "lemma",
    "inductive",
    "structure",
    "function",
    "class",
    "interface",
    "var",
    "func",
    "val",
    "abbrev",
    "macro_rules!",
];

pub fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Where the word that ends at `cursor` starts.
pub fn word_start(text: &str, cursor: usize) -> usize {
    text[..cursor]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(cursor, |(at, _)| at)
}

/// The word that holds byte `offset`; empty when none does.
pub fn word_at(text: &str, offset: usize) -> Range<usize> {
    let end = offset
        + text[offset..]
            .find(|c| !is_word(c))
            .unwrap_or(text.len() - offset);
    if end == offset {
        offset..offset
    } else {
        word_start(text, offset)..end
    }
}

/// The words of `text` that begin like the one at `typed`, without that one.
pub fn words(text: &str, typed: Range<usize>) -> Vec<Completion> {
    let prefix = &text[typed.clone()];
    let mut found = BTreeSet::new();
    let mut at = 0;
    for word in text.split_inclusive(|c| !is_word(c)) {
        let start = at;
        at += word.len();
        let word = word.trim_end_matches(|c| !is_word(c));
        if start != typed.start
            && word.len() > 2
            && !word.starts_with(|c: char| c.is_numeric())
            && begins(word, prefix)
            && word != prefix
        {
            found.insert(word);
        }
    }
    found
        .into_iter()
        .take(MAX_WORDS)
        .map(|word| Completion {
            label: word.to_owned(),
            insert: word.to_owned(),
            detail: None,
        })
        .collect()
}

/// Whether `word` is worth offering for what was typed, in any case.
pub fn begins(word: &str, typed: &str) -> bool {
    let mut letters = word.chars().flat_map(char::to_lowercase);
    typed
        .chars()
        .flat_map(char::to_lowercase)
        .all(|c| letters.next() == Some(c))
}

/// The word at `offset` and the byte where `text` declares it, if it does.
pub fn declaration(text: &str, offset: usize) -> Option<usize> {
    let name = &text[word_at(text, offset)];
    if name.is_empty() {
        return None;
    }
    text.match_indices(name).map(|(at, _)| at).find(|&at| {
        let whole = !text[at + name.len()..].starts_with(is_word);
        let before = text[..at].trim_end();
        let before = before.strip_suffix("mut").unwrap_or(before).trim_end();
        let keyword = before.rsplit(char::is_whitespace).next().unwrap_or("");
        whole && before.len() < at && DECLARE.contains(&keyword)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_of_the_text_are_offered_by_their_beginning() {
        let text = "let Total = totals + tot";
        let labels: Vec<_> = words(text, 21..24).into_iter().map(|c| c.label).collect();
        assert_eq!(labels, ["Total", "totals"]);
        assert_eq!(word_start(text, 24), 21);
    }

    #[test]
    fn a_name_is_found_where_it_is_declared() {
        let text = "use a::width;\nfn area(width: u8) {}\nlet mut total = 0;\ntotal + area(1)";
        let at = |needle: &str| text.rfind(needle).unwrap() + 1;
        assert_eq!(declaration(text, at("area")), text.find("area"));
        assert_eq!(declaration(text, at("total")), text.find("total"));
        assert_eq!(declaration(text, at("width")), None);
    }
}
