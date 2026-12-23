//! The catalog of Blood tests, read from the sources: nothing is built or run.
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

pub const ID: &str = "blood-tests";

#[derive(Debug, Default, Clone, Copy)]
pub struct BloodTests;

impl Provider for BloodTests {
    fn id(&self) -> &str {
        ID
    }

    fn category(&self) -> Category {
        Category::Tests
    }

    /// A package is a directory with `package.blood`; a source belongs to the nearest one.
    fn detect(&self, inventory: &Inventory) -> Result<Vec<Detection>, ProviderError> {
        let roots: Vec<PathBuf> = inventory
            .files
            .iter()
            .filter(|f| f.file_name().is_some_and(|n| n == "package.blood"))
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
                .filter(|f| is_blood(f) && owner(f) == Some(root))
                .cloned()
                .collect();
            files.sort();
            found.push(Detection {
                root: root.clone(),
                reason: "Blood package".into(),
                files,
            });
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
        let open = detection
            .files
            .iter()
            .any(|f| f == file)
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
            for (name, line) in cases(&text) {
                out.declarations.push(Declaration {
                    identity: Identity {
                        provider: ID.into(),
                        root: root.clone(),
                        path: relative.to_path_buf(),
                        key: name.clone(),
                    },
                    label: name,
                    line,
                    relation: relation(path, &[], file),
                    links: Vec::new(),
                });
            }
        }
        Ok(out)
    }
}

fn is_blood(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "blood")
}

/// Each `test "name"`, with its escapes read, and its line. Comments and other literals
/// are not code.
fn cases(source: &str) -> Vec<(String, usize)> {
    let mut found = Vec::new();
    let (mut rest, mut line, mut after_test) = (source, 1, false);
    while let Some(ch) = rest.chars().next() {
        let taken = if rest.starts_with("//") {
            rest.find('\n').unwrap_or(rest.len())
        } else if let Some(block) = rest.strip_prefix("\"\"\"") {
            after_test = false;
            block.find("\"\"\"").map_or(rest.len(), |end| end + 6)
        } else if let Some(raw) = rest.strip_prefix("r\"") {
            after_test = false;
            raw.find('"').map_or(rest.len(), |end| end + 3)
        } else if ch == '"' {
            let (text, taken) = quoted(rest);
            if std::mem::take(&mut after_test) {
                found.push((text, line));
            }
            taken
        } else if ch.is_alphanumeric() || ch == '_' {
            let end = rest
                .find(|c: char| !c.is_alphanumeric() && c != '_')
                .unwrap_or(rest.len());
            after_test = &rest[..end] == "test";
            end
        } else {
            after_test &= ch.is_whitespace();
            // A quote in a character literal does not open a string.
            match ["'\"'", "'\\\"'"].iter().find(|c| rest.starts_with(**c)) {
                Some(literal) => literal.len(),
                None => ch.len_utf8(),
            }
        };
        line += rest[..taken].matches('\n').count();
        rest = &rest[taken..];
    }
    found
}

/// The string opening at the start of `source`, and the bytes it takes.
fn quoted(source: &str) -> (String, usize) {
    let mut text = String::new();
    let mut chars = source.char_indices().skip(1);
    while let Some((at, ch)) = chars.next() {
        match ch {
            '"' => return (text, at + 1),
            '\\' => text.extend(chars.next().map(|(_, c)| match c {
                'n' => '\n',
                't' => '\t',
                other => other,
            })),
            other => text.push(other),
        }
    }
    (text, source.len())
}

#[cfg(test)]
mod tests {
    use super::cases;

    #[test]
    fn test_blocks_are_listed_by_name_and_text_is_not_code() {
        let source = "// test \"commented\" {}\nlet s = \"test \\\"inside\\\"\"\nlet q = '\"'\ntest \"first\" { }\nlet b = \"\"\"\ntest \"blocked\"\n\"\"\"\ntest \"wrong \\\"quoted\\\"\" (seed: u64) { }\nfn attest() { \"no\" }\n";
        assert_eq!(
            cases(source),
            [("first".to_owned(), 4), ("wrong \"quoted\"".to_owned(), 8)]
        );
    }
}
