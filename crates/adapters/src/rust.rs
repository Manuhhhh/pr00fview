//! Minimal Rust function scanner (spike; replace with tree-sitter later).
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
    let mut out = Vec::new();
    let mut depth: i32 = 0;
    let mut pending_cfg_test = false;
    let mut skip_until_depth: Option<i32> = None;

    for (i, line) in src.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("#[cfg(test)]") {
            pending_cfg_test = true;
        } else if pending_cfg_test && trimmed.starts_with("mod ") && trimmed.contains('{') {
            skip_until_depth = Some(depth);
            pending_cfg_test = false;
        } else if !trimmed.is_empty() && !trimmed.starts_with("#[") {
            pending_cfg_test = false;
        }

        if skip_until_depth.is_none() {
            if let Some(name) = fn_name(trimmed) {
                out.push(RustFn { name, line: i + 1 });
            }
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
