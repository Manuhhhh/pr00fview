//! Minimal Lean theorem scanner.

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

pub fn parse_theorems(src: &str) -> Vec<Theorem> {
    let lines: Vec<&str> = src.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let head = lines[i]
            .strip_prefix("theorem ")
            .or_else(|| lines[i].strip_prefix("lemma "));
        let Some(head) = head else {
            i += 1;
            continue;
        };
        // The block runs until the next unindented, non-empty line.
        let mut j = i + 1;
        while j < lines.len() && (lines[j].is_empty() || lines[j].starts_with(char::is_whitespace)) {
            j += 1;
        }
        let mut block = head.to_string();
        for l in &lines[i + 1..j] {
            block.push('\n');
            block.push_str(l);
        }
        let head = head.trim_start();
        let name_end = head.find(char::is_whitespace).unwrap_or(head.len());
        let name = head[..name_end].to_string();
        let name_off = block.len() - block.trim_start().len() + name_end;
        let after_name = &block[name_off.min(block.len())..];
        let (statement, proof) = match after_name.find(":=") {
            Some(p) => (&after_name[..p], &after_name[p + 2..]),
            None => (after_name, ""),
        };
        out.push(Theorem {
            name,
            line: i + 1,
            statement: statement.trim().to_string(),
            has_sorry: contains_word(proof, "sorry"),
        });
        i = j;
    }
    out
}

pub(crate) fn contains_word(hay: &str, word: &str) -> bool {
    hay.match_indices(word).any(|(p, _)| {
        let before = hay[..p].chars().next_back();
        let after = hay[p + word.len()..].chars().next();
        !before.is_some_and(is_ident) && !after.is_some_and(is_ident)
    })
}

pub(crate) fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '.' || c == '\''
}
