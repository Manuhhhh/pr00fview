//! The catalog of Rust tests, read from the sources: nothing is built or run.
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use pr00fview_core::{
    domain::panel::{Category, Declaration, Identity, relation},
    ports::{
        extension::{Detection, Discovery, Inventory, Provider, ProviderError},
        files::FileReader,
    },
};

pub const ID: &str = "rust-tests";

#[derive(Debug, Default, Clone, Copy)]
pub struct RustTests;

impl Provider for RustTests {
    fn id(&self) -> &str {
        ID
    }

    fn category(&self) -> Category {
        Category::Tests
    }

    /// A package is a directory with a `Cargo.toml`; a source belongs to the nearest one.
    fn detect(&self, inventory: &Inventory) -> Result<Vec<Detection>, ProviderError> {
        let roots: Vec<PathBuf> = inventory
            .files
            .iter()
            .filter(|f| f.file_name().is_some_and(|n| n == "Cargo.toml"))
            .map(|f| f.parent().unwrap_or(Path::new("")).to_path_buf())
            .collect();
        let owner = |file: &Path| {
            roots
                .iter()
                .filter(|r| file.starts_with(r))
                .max_by_key(|r| r.components().count())
        };
        let mut found = Vec::new();
        for root in &roots {
            let mut files: Vec<PathBuf> = inventory
                .files
                .iter()
                .filter(|f| is_rust(f) && owner(f) == Some(root))
                .cloned()
                .collect();
            files.sort();
            if !files.is_empty() {
                found.push(Detection {
                    root: root.clone(),
                    reason: "Cargo package".into(),
                    files,
                });
            }
        }
        Ok(found)
    }

    fn discover(
        &self,
        detection: &Detection,
        file: &Path,
        reader: &dyn FileReader,
    ) -> Result<Discovery, ProviderError> {
        let root = &detection.root;
        let open = (is_rust(file) && detection.files.iter().any(|f| f == file))
            .then(|| file.to_path_buf());
        let mut seen = HashSet::new();
        let mut out = Discovery::default();
        for path in open.iter().chain(&detection.files) {
            if !seen.insert(path) {
                continue;
            }
            let text = reader
                .read(path)
                .map_err(|e| e.to_string())
                .and_then(|b| String::from_utf8(b).map_err(|_| "not UTF-8 text".to_string()));
            let text = match text {
                Ok(text) => text,
                Err(message) if path == file => {
                    return Err(ProviderError(format!("{}: {message}", path.display())));
                }
                Err(message) => {
                    out.warnings
                        .push(format!("{}: file not read ({message})", path.display()));
                    continue;
                }
            };
            let relative = path.strip_prefix(root).unwrap_or(path);
            for (key, line) in cases(&text) {
                out.declarations.push(Declaration {
                    identity: Identity {
                        provider: ID.into(),
                        root: root.clone(),
                        path: relative.to_path_buf(),
                        key: key.clone(),
                    },
                    label: key,
                    line,
                    relation: relation(path, &[], file),
                    links: Vec::new(),
                });
            }
        }
        Ok(out)
    }
}

fn is_rust(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "rs")
}

/// Each `#[test]` function (or `#[some::test]`) as `inline_module::name`, with its line.
/// Tests written by macros are not seen.
fn cases(source: &str) -> Vec<(String, usize)> {
    let tokens = tokens(source);
    let text = |i: usize| tokens.get(i).map_or("", |t| t.0.as_str());
    let mut found = Vec::new();
    let mut modules: Vec<(String, usize)> = Vec::new();
    let (mut depth, mut marked, mut i) = (0_usize, false, 0);
    while i < tokens.len() {
        match text(i) {
            "#" if text(i + 1) == "[" => {
                let (mut end, mut open, mut path) = (i + 2, 1, "");
                let mut in_path = true;
                while end < tokens.len() && open > 0 {
                    match text(end) {
                        "[" => open += 1,
                        "]" => open -= 1,
                        "(" | "=" => in_path = false,
                        ":" => {}
                        word if in_path => path = word,
                        _ => {}
                    }
                    end += 1;
                }
                marked |= path == "test";
                i = end;
                continue;
            }
            "mod" if text(i + 2) == "{" => {
                modules.push((text(i + 1).to_owned(), depth));
                depth += 1;
                i += 3;
                continue;
            }
            "fn" if marked => {
                let mut key = String::new();
                for (module, _) in &modules {
                    key.push_str(module);
                    key.push_str("::");
                }
                key.push_str(text(i + 1));
                found.push((key, tokens[i].1));
                marked = false;
            }
            "{" => depth += 1,
            "}" => {
                depth = depth.saturating_sub(1);
                if modules.last().is_some_and(|m| m.1 == depth) {
                    modules.pop();
                }
            }
            _ => {}
        }
        i += 1;
    }
    found
}

/// Words and punctuation with their lines; comments and literals are left out.
fn tokens(source: &str) -> Vec<(String, usize)> {
    let c: Vec<char> = source.chars().collect();
    let at = |i: usize| c.get(i).copied().unwrap_or('\0');
    let word = |ch: char| ch.is_alphanumeric() || ch == '_';
    let (mut out, mut i, mut line) = (Vec::new(), 0, 1);
    while i < c.len() {
        let start = i;
        match c[i] {
            '/' if at(i + 1) == '/' => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            '/' if at(i + 1) == '*' => {
                let mut open = 0;
                while i < c.len() {
                    if c[i] == '/' && at(i + 1) == '*' {
                        open += 1;
                        i += 2;
                    } else if c[i] == '*' && at(i + 1) == '/' {
                        open -= 1;
                        i += 2;
                        if open == 0 {
                            break;
                        }
                    } else {
                        i += 1;
                    }
                }
            }
            '"' => i = string_end(&c, i + 1),
            '\'' if at(i + 1) == '\\' => {
                i += 3;
                while i < c.len() && c[i] != '\'' {
                    i += 1;
                }
                i += 1;
            }
            // A character literal; otherwise it opens a lifetime.
            '\'' if at(i + 2) == '\'' => i += 3,
            ch if word(ch) => {
                while i < c.len() && word(c[i]) {
                    i += 1;
                }
                let text: String = c[start..i].iter().collect();
                let hashes = c[i..].iter().take_while(|&&ch| ch == '#').count();
                if matches!(text.as_str(), "r" | "br" | "cr") && at(i + hashes) == '"' {
                    i += hashes + 1;
                    while i < c.len() && !(c[i] == '"' && (1..=hashes).all(|k| at(i + k) == '#')) {
                        i += 1;
                    }
                    i += hashes + 1;
                } else {
                    out.push((text, line));
                }
            }
            ch => {
                if !ch.is_whitespace() {
                    out.push((ch.to_string(), line));
                }
                i += 1;
            }
        }
        line += c[start..i.min(c.len())]
            .iter()
            .filter(|&&ch| ch == '\n')
            .count();
    }
    out
}

/// Past the quote that closes a string whose content starts at `i`.
fn string_end(c: &[char], mut i: usize) -> usize {
    while i < c.len() && c[i] != '"' {
        i += if c[i] == '\\' { 2 } else { 1 };
    }
    i + 1
}

#[cfg(test)]
mod tests {
    use super::cases;

    #[test]
    fn tests_are_listed_under_their_inline_modules_and_text_is_not_code() {
        let source = r##"
// #[test] fn commented() {}
/* #[test]
   fn blocked() {} */
const S: &str = "#[test] fn quoted() {}";
const R: &str = r#"mod x { #[test] fn raw() {} }"#;
#[test]
fn top<'a>() { let _ = ('{', '\''); }
#[cfg(test)]
mod tests {
    #[tokio::test(flavor = "current_thread")]
    #[should_panic]
    async fn inner() {}
    fn helper() {}
    mod deeper {
        #[test]
        fn leaf() {}
    }
}
#[test]
fn after() {}
"##;
        let found: Vec<_> = cases(source);
        let expected = [
            ("top", 8),
            ("tests::inner", 13),
            ("tests::deeper::leaf", 17),
            ("after", 21),
        ];
        assert_eq!(found, expected.map(|(k, l)| (k.to_owned(), l)));
    }
}
