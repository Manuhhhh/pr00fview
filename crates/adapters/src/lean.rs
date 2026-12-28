//! Text scanner for Lean theorems, and the reader for `#print axioms` output.
use pr00fview_core::{
    domain::symbols::contains_word,
    ports::{analysis::TheoremScanner, check::EvidenceReader},
};

pub use pr00fview_core::domain::symbols::Theorem;

/// Lean analysis for the theorem-scanner port.
#[derive(Debug, Clone, Copy, Default)]
pub struct LeanScanner;

impl TheoremScanner for LeanScanner {
    fn theorems(&self, lean_source: &str) -> Vec<Theorem> {
        parse_theorems(lean_source)
    }
}

/// Reads Lean's `#print axioms` lines for the evidence port.
#[derive(Debug, Clone, Copy, Default)]
pub struct LeanEvidence;

impl EvidenceReader for LeanEvidence {
    fn evidence(&self, output: &str, theorem: &str) -> Result<Option<Vec<String>>, String> {
        evidence_of(output, theorem).map_err(String::from)
    }
}

/// What a Lean source declares, including what the scanner could not read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scan {
    pub theorems: Vec<Theorem>,
    pub unsupported: Vec<Unsupported>,
}

/// A declaration or construct that is not listed as a theorem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsupported {
    /// 1-based line.
    pub line: usize,
    pub reason: &'static str,
}

/// The theorems of [`scan`]; what it could not read is left out.
pub fn parse_theorems(src: &str) -> Vec<Theorem> {
    scan(src).theorems
}

/// Reads the `theorem` and `lemma` declarations of `src`, named by their open namespaces.
///
/// This reads text, not Lean syntax trees: macros and custom commands are not expanded.
pub fn scan(src: &str) -> Scan {
    let mut out = Scan::default();
    let code = mask(src, &mut out.unsupported);
    let mut start = 0;
    let lines: Vec<(usize, &str)> = code
        .split_inclusive('\n')
        .map(|line| {
            let at = start;
            start += line.len();
            (at, line)
        })
        .collect();
    // Open `namespace`, `section` and `mutual` scopes; only namespaces qualify names.
    let mut scopes: Vec<Option<&str>> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let (at, line) = lines[i];
        let number = i + 1;
        i += 1;
        let Some((keyword, after)) = declaration(line) else {
            if !scope_command(line, &mut scopes)
                && line
                    .split_whitespace()
                    .any(|word| matches!(word, "theorem" | "lemma"))
            {
                out.unsupported.push(Unsupported {
                    line: number,
                    reason: "unrecognized theorem declaration",
                });
            }
            continue;
        };
        // The block runs until the next command at the same or a lower indentation.
        let indent = indentation(line);
        let mut end = at + line.len();
        while let Some(&(next_at, next)) = lines.get(i) {
            let text = next.trim();
            if !text.is_empty() {
                let command = declaration(next).is_some()
                    || matches!(
                        text.split_whitespace().next(),
                        Some("namespace" | "section" | "end" | "mutual")
                    );
                // Pattern-matching arms may sit at the declaration's own indentation.
                if command || (indentation(next) <= indent && !text.starts_with('|')) {
                    break;
                }
                end = next_at + next.len();
            }
            i += 1;
        }
        if keyword == "example" {
            out.unsupported.push(Unsupported {
                line: number,
                reason: "`example` has no name to check",
            });
            continue;
        }
        let from = at + after;
        let Some((name, after_name)) = name_in(&code[from..end]) else {
            out.unsupported.push(Unsupported {
                line: number,
                reason: "theorem without a name",
            });
            continue;
        };
        let body = from + after_name;
        let (statement_end, proof) = match code[body..end].find(":=") {
            Some(p) => (body + p, &code[body + p + 2..end]),
            None => (end, ""),
        };
        out.theorems.push(Theorem {
            name: qualified(&scopes, name),
            line: number,
            statement: src[body..statement_end].trim().to_string(),
            has_sorry: contains_word(proof, "sorry"),
        });
    }
    out.unsupported.sort_by_key(|u| u.line);
    out
}

/// `src` with comments, strings and character literals turned into spaces. Byte offsets and
/// line breaks are kept. What never closes is kept as written and reported.
fn mask(src: &str, unsupported: &mut Vec<Unsupported>) -> String {
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    while let Some(c) = src[i..].chars().next() {
        let rest = &src[i..];
        let after_ident = src[..i]
            .chars()
            .next_back()
            .is_some_and(|p| p.is_alphanumeric() || matches!(p, '_' | '\''));
        let (len, blank, open) = if rest.starts_with("--") {
            (rest.find('\n').unwrap_or(rest.len()), true, None)
        } else if rest.starts_with("/-") {
            match block_comment_len(rest) {
                Some(len) => (len, true, None),
                None => (2, false, Some("unterminated block comment")),
            }
        } else if c == '"' {
            match closing(rest, '"') {
                Some(len) => (len, true, None),
                None => (1, false, Some("unterminated string")),
            }
        } else if c == '\'' && !after_ident {
            let mut chars = rest.chars().skip(1);
            match (chars.next(), chars.next()) {
                (Some('\\'), _) => {
                    closing(rest, '\'').map_or((1, false, None), |n| (n, true, None))
                }
                (Some(x), Some('\'')) => (x.len_utf8() + 2, true, None),
                _ => (1, false, None),
            }
        } else if c == '«' {
            // An escaped identifier: whatever it holds is part of a name.
            let len = rest.find('»').map_or(c.len_utf8(), |p| p + '»'.len_utf8());
            (len, false, None)
        } else {
            (c.len_utf8(), false, None)
        };
        if let Some(reason) = open {
            unsupported.push(Unsupported {
                line: src[..i].matches('\n').count() + 1,
                reason,
            });
        }
        if blank {
            out.extend(
                rest[..len]
                    .bytes()
                    .map(|b| if b == b'\n' { '\n' } else { ' ' }),
            );
        } else {
            out.push_str(&rest[..len]);
        }
        i += len;
    }
    out
}

/// Bytes of the (nestable) block comment at the start of `text`, if it closes.
fn block_comment_len(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = 0;
    while let Some(c) = text[i..].chars().next() {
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
            i += c.len_utf8();
        }
    }
    None
}

/// Bytes of the literal at the start of `text` up to the next unescaped `quote`.
fn closing(text: &str, quote: char) -> Option<usize> {
    let mut escaped = false;
    for (i, c) in text.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            c if c == quote => return Some(i + 1),
            _ => {}
        }
    }
    None
}

fn indentation(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// The `theorem`, `lemma` or `example` opening `line`, past attributes, modifiers and
/// `… in` prefixes, with the offset just after the keyword.
fn declaration(line: &str) -> Option<(&str, usize)> {
    let mut rest = line.trim_start();
    loop {
        if let Some(attributes) = rest.strip_prefix('@') {
            let mut depth = 0usize;
            let close = attributes.char_indices().find(|&(_, c)| {
                match c {
                    '[' => depth += 1,
                    ']' => depth = depth.saturating_sub(1),
                    _ => {}
                }
                depth == 0
            })?;
            rest = attributes[close.0 + close.1.len_utf8()..].trim_start();
            continue;
        }
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let (word, tail) = rest.split_at(end);
        rest = match word {
            "theorem" | "lemma" | "example" => {
                return Some((word, line.len() - tail.len()));
            }
            "private" | "protected" | "public" | "noncomputable" | "nonrec" | "unsafe"
            | "partial" | "scoped" | "local" => tail.trim_start(),
            "set_option" | "open" | "omit" | "include" | "variable" => {
                tail.split_once(" in ")?.1.trim_start()
            }
            _ => return None,
        };
    }
}

/// Applies a `namespace`, `section`, `mutual` or `end` line to the open `scopes`.
fn scope_command<'a>(line: &'a str, scopes: &mut Vec<Option<&'a str>>) -> bool {
    let mut words = line
        .split_whitespace()
        .skip_while(|word| matches!(*word, "noncomputable" | "public"));
    let command = words.next();
    let name = words.next();
    match command {
        Some("namespace") => {
            scopes.extend(name.into_iter().flat_map(|n| n.split('.')).map(Some));
        }
        Some("section") => {
            let parts = name.map_or(1, |n| n.split('.').count());
            scopes.resize(scopes.len() + parts, None);
        }
        Some("mutual") => scopes.push(None),
        Some("end") => {
            let parts = name.map_or(1, |n| n.split('.').count());
            scopes.truncate(scopes.len().saturating_sub(parts));
        }
        _ => return false,
    }
    true
}

/// The declared name at the start of `code`, and the offset where the statement begins.
fn name_in(code: &str) -> Option<(&str, usize)> {
    let start = indentation(code);
    let mut escaped = false;
    let end = code[start..]
        .char_indices()
        .find(|&(p, c)| {
            match c {
                '«' => escaped = true,
                '»' => escaped = false,
                _ => {}
            }
            // `a:=b` stays whole, so it is rejected as a name instead of trimmed into one.
            let stops = c.is_whitespace()
                || matches!(c, '(' | '{' | '[' | '⦃')
                || (c == ':' && !code[start + p + 1..].starts_with('='));
            !escaped && stops
        })
        .map_or(code.len(), |(p, _)| start + p);
    let mut name = &code[start..end];
    let mut after = end;
    // `name.{u v}` declares universes, which are not part of the name.
    if let Some(stripped) = name.strip_suffix('.')
        && code[end..].starts_with('{')
    {
        name = stripped;
        after += code[end..].find('}').map_or(0, |p| p + 1);
    }
    (!name.is_empty()).then_some((name, after))
}

fn qualified(scopes: &[Option<&str>], name: &str) -> String {
    if let Some(rooted) = name.strip_prefix("_root_.") {
        return rooted.to_string();
    }
    let mut parts: Vec<&str> = scopes.iter().flatten().copied().collect();
    parts.push(name);
    parts.join(".")
}

/// Evidence for `name`: `Ok(None)` when no line mentions it, `Err` when the
/// evidence is ambiguous (several mentions) or not Lean's exact line format.
fn evidence_of(output: &str, name: &str) -> Result<Option<Vec<String>>, &'static str> {
    let marker = format!("'{name}' ");
    let mut mentions = output.lines().filter(|line| line.contains(&marker));
    let Some(line) = mentions.next() else {
        return Ok(None);
    };
    if mentions.next().is_some() {
        return Err("conflicting #print axioms evidence");
    }
    exact_evidence(line.trim_end(), name)
        .map(Some)
        .ok_or("malformed #print axioms evidence")
}

/// Parses a whole line that is exactly one of Lean's two `#print axioms` forms.
fn exact_evidence(line: &str, name: &str) -> Option<Vec<String>> {
    let rest = line.strip_prefix(&format!("'{name}' "))?;
    if rest == "does not depend on any axioms" {
        return Some(Vec::new());
    }
    let list = rest
        .strip_prefix("depends on axioms: [")?
        .strip_suffix(']')?;
    let axioms: Vec<String> = list.split(", ").map(String::from).collect();
    axioms.iter().all(|a| is_axiom_name(a)).then_some(axioms)
}

pub(crate) fn is_axiom_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '\''))
}
