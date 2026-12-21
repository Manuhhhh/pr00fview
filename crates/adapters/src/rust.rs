//! Minimal Rust function scanner (spike; replace with tree-sitter later).
use crate::sha256::sha256_hex;
use proofview_core::ports::analysis::FunctionScanner;

pub use proofview_core::domain::symbols::RustFn;

/// Rust analysis for the function-scanner port.
#[derive(Debug, Clone, Copy, Default)]
pub struct RustScanner;

impl FunctionScanner for RustScanner {
    fn functions(&self, rust_source: &str) -> Vec<RustFn> {
        parse_functions(rust_source)
    }
}

/// Lists functions outside `#[cfg(test)]` modules. Brace counting ignores
/// strings and comments, which is acceptable for the spike.
pub fn parse_functions(src: &str) -> Vec<RustFn> {
    scan(src)
        .into_iter()
        .map(|f| RustFn {
            name: f.name,
            line: f.line,
        })
        .collect()
}

/// A function with its source extent: first line through the line holding the closing brace
/// of its body. A body-less `fn` declaration ends on its own line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FnExtent {
    pub name: String,
    /// 1-based line of the `fn` keyword.
    pub line: usize,
    /// 1-based line of the closing brace (or of the `;` of a declaration).
    pub end_line: usize,
}

/// Content hash of one function's exact text (SHA-256, lowercase hex). No normalization:
/// any byte change inside the extent, whitespace included, changes the hash. Moving the
/// function without editing it does not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FnHash {
    pub name: String,
    /// 1-based line of the `fn` keyword.
    pub line: usize,
    pub hash: String,
}

/// Same functions as [`parse_functions`], each with its extent.
pub fn parse_function_extents(src: &str) -> Vec<FnExtent> {
    scan(src)
        .into_iter()
        .map(|f| FnExtent {
            name: f.name,
            line: f.line,
            end_line: f.end_line,
        })
        .collect()
}

/// Same functions as [`parse_functions`], each hashed from its own text only: the lines of
/// its extent joined as written, without the final line terminator.
pub fn function_hashes(src: &str) -> Vec<FnHash> {
    scan(src)
        .into_iter()
        .map(|f| FnHash {
            hash: sha256_hex(&src.as_bytes()[f.start..f.end]),
            name: f.name,
            line: f.line,
        })
        .collect()
}

struct Found {
    name: String,
    line: usize,
    end_line: usize,
    /// Byte range of the extent text.
    start: usize,
    end: usize,
}

fn scan(src: &str) -> Vec<Found> {
    let mut out = Vec::new();
    let mut offset = 0;
    let mut depth: i32 = 0;
    let mut pending_cfg_test = false;
    let mut skip_until_depth: Option<i32> = None;

    for (i, raw) in src.split_inclusive('\n').enumerate() {
        let line_start = offset;
        offset += raw.len();
        let line = raw.strip_suffix('\n').unwrap_or(raw);
        let line = line.strip_suffix('\r').unwrap_or(line);
        let trimmed = line.trim();
        if trimmed.starts_with("#[cfg(test)]") {
            pending_cfg_test = true;
        } else if pending_cfg_test && trimmed.starts_with("mod ") && trimmed.contains('{') {
            skip_until_depth = Some(depth);
            pending_cfg_test = false;
        } else if !trimmed.is_empty() && !trimmed.starts_with("#[") {
            pending_cfg_test = false;
        }

        if skip_until_depth.is_none()
            && let Some(name) = fn_name(trimmed)
        {
            let end = extent_end(src, line_start);
            out.push(Found {
                name,
                line: i + 1,
                // `i` newlines precede this line; only the extent itself is counted.
                end_line: i + 1 + src[line_start..end].matches('\n').count(),
                start: line_start,
                end,
            });
        }

        depth += line.matches('{').count() as i32 - line.matches('}').count() as i32;
        if skip_until_depth.is_some_and(|d| depth <= d) {
            skip_until_depth = None;
        }
    }
    out
}

fn fn_name(line: &str) -> Option<String> {
    let mut rest = line;
    loop {
        let before = rest;
        for kw in ["pub", "const", "unsafe", "async"] {
            if let Some(r) = rest.strip_prefix(kw).filter(|r| r.starts_with([' ', '('])) {
                rest = r.trim_start();
                if kw == "pub" && rest.starts_with('(') {
                    rest = rest.split_once(')')?.1.trim_start();
                }
            }
        }
        if rest == before {
            break;
        }
    }
    let rest = rest.strip_prefix("fn ")?.trim_start();
    let end = rest
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    (end > 0).then(|| rest[..end].to_string())
}

/// Byte offset just past the last line of the function starting at line `from`: the line
/// with the closing brace of its body, or the line with the `;` of a declaration. Strings,
/// raw strings, comments and char literals are skipped. Unterminated input ends at EOF.
fn extent_end(src: &str, from: usize) -> usize {
    let b = src.as_bytes();
    let (mut i, mut nest, mut depth) = (from, 0i32, 0i32);
    let mut in_body = false;
    while i < b.len() {
        match b[i] {
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                let (mut level, mut j) = (1, i + 2);
                while j < b.len() && level > 0 {
                    if b[j] == b'/' && b.get(j + 1) == Some(&b'*') {
                        level += 1;
                        j += 2;
                    } else if b[j] == b'*' && b.get(j + 1) == Some(&b'/') {
                        level -= 1;
                        j += 2;
                    } else {
                        j += 1;
                    }
                }
                i = j;
                continue;
            }
            b'"' => {
                i = skip_string(b, i + 1);
                continue;
            }
            b'r' if i == 0 || !is_ident_byte(b[i - 1]) => {
                let hashes = b[i + 1..].iter().take_while(|&&c| c == b'#').count();
                if b.get(i + 1 + hashes) == Some(&b'"') {
                    i = skip_raw_string(b, i + 2 + hashes, hashes);
                    continue;
                }
            }
            b'\'' => {
                i = skip_char_or_lifetime(src, i);
                continue;
            }
            b'(' | b'[' => nest += 1,
            b')' | b']' => nest -= 1,
            b';' if !in_body && nest <= 0 => break,
            b'{' => {
                in_body = true;
                depth += 1;
            }
            b'}' if in_body => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
        i += 1;
    }
    let end = src[i.min(src.len())..]
        .find('\n')
        .map_or(src.len(), |n| i + n);
    let text = &src[..end];
    text.strip_suffix('\r').unwrap_or(text).len()
}

fn is_ident_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// Index just past the closing quote of a string whose opening quote is before `i`.
fn skip_string(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && b[i] != b'"' {
        i += if b[i] == b'\\' { 2 } else { 1 };
    }
    i + 1
}

fn skip_raw_string(b: &[u8], mut i: usize, hashes: usize) -> usize {
    while i < b.len() {
        if b[i] == b'"' && b[i + 1..].iter().take_while(|&&c| c == b'#').count() >= hashes {
            return i + 1 + hashes;
        }
        i += 1;
    }
    i
}

/// `'x'` and `'\n'` are skipped whole; a lifetime such as `'a` only loses its quote.
fn skip_char_or_lifetime(src: &str, i: usize) -> usize {
    let b = src.as_bytes();
    if b.get(i + 1) == Some(&b'\\') {
        let mut j = i + 2;
        while j < b.len() && b[j] != b'\'' {
            j += 1;
        }
        return j + 1;
    }
    match src[i + 1..].chars().next() {
        Some(c) if b.get(i + 1 + c.len_utf8()) == Some(&b'\'') => i + 2 + c.len_utf8(),
        _ => i + 1,
    }
}
