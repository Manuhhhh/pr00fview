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
/// A `private` one is named `private <name>`, so it never matches a public theorem.
///
/// Nothing is read from a comment, string or interpolation that never closes.
///
/// This reads text, not Lean syntax trees: macros and custom commands are not expanded.
pub fn scan(src: &str) -> Scan {
    let mut out = Scan::default();
    let mut code = mask(src, &mut out.unsupported);
    cut_at_stray_scope(&mut code, &mut out.unsupported);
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
    // A `private` written on the lines before the declaration it modifies.
    let mut private_above = false;
    let mut i = 0;
    while i < lines.len() {
        let (at, line) = lines[i];
        let number = i + 1;
        i += 1;
        let (rest, private) = modifiers(line);
        let private = private || private_above;
        private_above = private && rest.is_empty();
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
                let command = declaration(next).is_some() || scope_words(next).is_some();
                // Pattern-matching arms may sit at the declaration's own indentation.
                if command || (indentation(next) <= indent && !text.starts_with('|')) {
                    break;
                }
                end = next_at + next.len();
            }
            i += 1;
        }
        // The block runs into what never closes: neither its end nor its proof is known.
        if code[at..end].contains(CUT) {
            continue;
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
        let statement_end = code[body..end].find(":=").map_or(end, |p| body + p);
        let mut name = qualified(&scopes, name);
        if private {
            name.insert_str(0, "private ");
        }
        out.theorems.push(Theorem {
            name,
            line: number,
            statement: src[body..statement_end].trim().to_string(),
            // Pattern arms have no `:=`, so the whole declaration is searched.
            has_sorry: contains_word(&code[body..end], "sorry"),
        });
    }
    out.unsupported.sort_by_key(|u| u.line);
    out
}

/// A scope command anywhere but alone on its line would be missed, and every later name would
/// be wrong, so nothing from that line on is trusted.
fn cut_at_stray_scope(code: &mut String, unsupported: &mut Vec<Unsupported>) {
    let is_scope = |word: &str| matches!(word, "namespace" | "section" | "mutual" | "end");
    let mut at = 0;
    for (index, line) in code.split_inclusive('\n').enumerate() {
        let mut words = modifiers(line).0.split_whitespace();
        let stray = match words.next() {
            // A scope word is reserved: as a "name" it is a second command.
            Some(first) if is_scope(first) => {
                words.next().is_some_and(is_scope) || words.next().is_some()
            }
            _ => words.any(is_scope),
        };
        if stray {
            code.truncate(at);
            code.push(CUT);
            unsupported.push(Unsupported {
                line: index + 1,
                reason: "scope command that is not alone on its line",
            });
            return;
        }
        at += line.len();
    }
}

/// Marks where [`mask`] stopped reading.
const CUT: char = '\0';

/// `src` with comments, strings and character literals turned into spaces. Byte offsets and
/// line breaks are kept. The code inside `{…}` of an interpolated string stays. At what never
/// closes, the text ends with [`CUT`] and the reason is reported.
fn mask(src: &str, unsupported: &mut Vec<Unsupported>) -> String {
    let mut out = String::with_capacity(src.len());
    if let Err((at, reason)) = lex_code(src, 0, false, &mut out) {
        out.truncate(at);
        out.push(CUT);
        unsupported.push(Unsupported {
            line: src[..at].matches('\n').count() + 1,
            reason,
        });
    }
    out
}

/// Where lexing had to stop, and why.
type Unclosed = (usize, &'static str);

/// Lexes code from `i` into `out`: to the end of `src`, or in an interpolation past the `}`
/// that closes it. Returns where it stopped.
fn lex_code(
    src: &str,
    mut i: usize,
    interpolation: bool,
    out: &mut String,
) -> Result<usize, Unclosed> {
    let start = i;
    let mut depth = 0usize;
    while let Some(c) = src[i..].chars().next() {
        let rest = &src[i..];
        let after_ident = src[..i].chars().next_back().is_some_and(is_ident_char);
        let (len, blank) = if rest.starts_with("--") {
            (rest.find('\n').unwrap_or(rest.len()), true)
        } else if rest.starts_with("/-") {
            let len = block_comment_len(rest).ok_or((i, "unterminated block comment"))?;
            (len, true)
        } else if c == 'r' && !after_ident && raw_quotes(rest).is_some() {
            let hashes = raw_quotes(rest).unwrap_or(0);
            let open = hashes + 2;
            let close = format!("\"{}", "#".repeat(hashes));
            let len = rest[open..]
                .find(&close)
                .ok_or((i, "unterminated raw string"))?;
            (open + len + close.len(), true)
        } else if c == '"' {
            i = lex_string(src, i, is_interpolated(&src[..i]), out)?;
            continue;
        } else if c == '\'' && !after_ident {
            let mut chars = rest.chars().skip(1);
            match (chars.next(), chars.next()) {
                (Some('\\'), _) => closing(rest, '\'').map_or((1, false), |n| (n, true)),
                (Some(x), Some('\'')) => (x.len_utf8() + 2, true),
                _ => (1, false),
            }
        } else if c == '«' {
            // An escaped identifier: whatever it holds is part of a name.
            let len = rest.find('»').map_or(c.len_utf8(), |p| p + '»'.len_utf8());
            (len, false)
        } else {
            if interpolation {
                match c {
                    '{' => depth += 1,
                    '}' if depth == 0 => {
                        out.push(c);
                        return Ok(i + 1);
                    }
                    '}' => depth -= 1,
                    _ => {}
                }
            }
            (c.len_utf8(), false)
        };
        if blank {
            blank_into(out, &rest[..len]);
        } else {
            out.push_str(&rest[..len]);
        }
        i += len;
    }
    if interpolation {
        Err((start, "unterminated interpolation"))
    } else {
        Ok(i)
    }
}

/// Blanks the string opening at `start`, lexing its `{…}` as code when it interpolates.
fn lex_string(
    src: &str,
    start: usize,
    interpolated: bool,
    out: &mut String,
) -> Result<usize, Unclosed> {
    let unterminated = (start, "unterminated string");
    let mut i = start + 1;
    let mut escaped = false;
    let mut open_braces = 0usize;
    out.push(' ');
    while let Some(c) = src[i..].chars().next() {
        if !escaped && interpolated && c == '{' {
            out.push(c);
            i = lex_code(src, i + 1, true, out).map_err(|_| unterminated)?;
            continue;
        }
        blank_into(out, &src[i..i + c.len_utf8()]);
        i += c.len_utf8();
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '{' => open_braces += 1,
            '}' => open_braces = open_braces.saturating_sub(1),
            '"' if !interpolated && open_braces > 0 && would_hide_code(&src[i..]) => {
                return Err((start, "string that may be interpolated"));
            }
            '"' => return Ok(i),
            _ => {}
        }
    }
    Err(unterminated)
}

/// Whether `after`, what follows a string with an open `{`, reads as the inside of an
/// unrecognized interpolation that could hide code: another quote with a comment or a `sorry`.
fn would_hide_code(after: &str) -> bool {
    let line = after.lines().next().unwrap_or_default();
    line.contains('"') && ["/-", "--", "sorry"].iter().any(|t| line.contains(t))
}

fn blank_into(out: &mut String, text: &str) {
    out.extend(text.bytes().map(|b| if b == b'\n' { '\n' } else { ' ' }));
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '\'')
}

/// The number of `#` of the raw string `r#…"` at the start of `text`, if it is one.
fn raw_quotes(text: &str) -> Option<usize> {
    let after = text.strip_prefix('r')?;
    let quote = after.trim_start_matches('#');
    quote.starts_with('"').then(|| after.len() - quote.len())
}

/// Whether the string written after `before` reads `{…}` as code: `s!"…"` and the like, or
/// the message of one of the core logging commands.
fn is_interpolated(before: &str) -> bool {
    if let Some(prefix) = before.strip_suffix('!') {
        return prefix.chars().next_back().is_some_and(is_ident_char);
    }
    matches!(
        before.split_whitespace().next_back(),
        Some("throwError" | "logInfo" | "logWarning" | "logError" | "dbg_trace")
    )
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

/// `line` past its attributes, modifiers and `… in` prefixes, and whether one is `private`.
fn modifiers(line: &str) -> (&str, bool) {
    let mut rest = line.trim_start();
    let mut private = false;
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
            });
            let Some((at, c)) = close else {
                return (rest, private);
            };
            rest = attributes[at + c.len_utf8()..].trim_start();
            continue;
        }
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let (word, tail) = rest.split_at(end);
        rest = match word {
            "private" => {
                private = true;
                tail.trim_start()
            }
            "protected" | "public" | "meta" | "noncomputable" | "nonrec" | "unsafe" | "partial"
            | "scoped" | "local" => tail.trim_start(),
            "set_option" | "open" | "omit" | "include" | "variable" => {
                match tail.split_once(" in ") {
                    Some((_, after)) => after.trim_start(),
                    None => return (rest, private),
                }
            }
            _ => return (rest, private),
        };
    }
}

/// The `theorem`, `lemma` or `example` opening `line`, with the offset just after the keyword.
fn declaration(line: &str) -> Option<(&str, usize)> {
    let (rest, _) = modifiers(line);
    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    let (word, tail) = rest.split_at(end);
    matches!(word, "theorem" | "lemma" | "example").then(|| (word, line.len() - tail.len()))
}

/// The `namespace`, `section`, `mutual` or `end` opening `line`, and the name it takes.
fn scope_words(line: &str) -> Option<(&str, Option<&str>)> {
    let mut words = modifiers(line).0.split_whitespace();
    let command = words.next()?;
    matches!(command, "namespace" | "section" | "mutual" | "end").then(|| (command, words.next()))
}

/// Applies a `namespace`, `section`, `mutual` or `end` line to the open `scopes`.
fn scope_command<'a>(line: &'a str, scopes: &mut Vec<Option<&'a str>>) -> bool {
    let Some((command, name)) = scope_words(line) else {
        return false;
    };
    let parts = name.map_or(1, |n| n.split('.').count());
    match command {
        "namespace" => scopes.extend(name.into_iter().flat_map(|n| n.split('.')).map(Some)),
        "section" => scopes.resize(scopes.len() + parts, None),
        "mutual" => scopes.push(None),
        _ => scopes.truncate(scopes.len().saturating_sub(parts)),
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
