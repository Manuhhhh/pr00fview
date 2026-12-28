//! Symbols found in Rust and Lean sources, and the name rules they follow.

/// A Rust function found by analysis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustFn {
    pub name: String,
    /// 1-based line of the `fn` keyword.
    pub line: usize,
}

/// A Lean theorem found by analysis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theorem {
    pub name: String,
    /// 1-based line of the `theorem` keyword.
    pub line: usize,
    /// Everything between the name and the first `:=`.
    pub statement: String,
    /// `sorry` appears after the first `:=`.
    pub has_sorry: bool,
}

/// What a Lean source declares, including what the scanner could not read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LeanScan {
    pub theorems: Vec<Theorem>,
    pub unsupported: Vec<Unsupported>,
}

/// A declaration or construct that is not listed as a theorem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsupported {
    /// 1-based line.
    pub line: usize,
    pub reason: &'static str,
    /// Reading stopped here: nothing after it is listed.
    pub stops: bool,
}

/// True when `word` occurs in `hay` with no identifier character on either side.
pub fn contains_word(hay: &str, word: &str) -> bool {
    hay.match_indices(word).any(|(p, _)| {
        let before = hay[..p].chars().next_back();
        let after = hay[p + word.len()..].chars().next();
        !before.is_some_and(is_ident) && !after.is_some_and(is_ident)
    })
}

pub(super) fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '.' || c == '\''
}

/// Dotted Lean identifiers only, so a name can never inject Lean syntax.
pub fn is_simple_name(name: &str) -> bool {
    !name.is_empty()
        && name.split('.').all(|seg| {
            let mut chars = seg.chars();
            chars.next().is_some_and(|c| c.is_alphabetic() || c == '_')
                && chars.all(|c| c.is_alphanumeric() || c == '_' || c == '\'')
        })
}
