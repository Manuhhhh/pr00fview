//! The catalog of Bun tests, read from the sources: nothing is run.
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

use crate::vitest::{read_capped, read_cases};

pub const ID: &str = "bun";

#[derive(Debug, Default, Clone, Copy)]
pub struct Bun;

impl Provider for Bun {
    fn id(&self) -> &str {
        ID
    }

    fn category(&self) -> Category {
        Category::Tests
    }

    /// A package (a directory with `package.json`) whose tests are Bun's: it has a
    /// `bunfig.toml`, a script says `bun test`, or a test file imports `bun:test`.
    fn detect(&self, inventory: &Inventory) -> Result<Vec<Detection>, ProviderError> {
        let roots: Vec<PathBuf> = inventory
            .files
            .iter()
            .filter(|f| f.file_name().is_some_and(|n| n == "package.json"))
            .map(|f| f.parent().unwrap_or(Path::new("")).to_path_buf())
            .collect();
        let owner = |file: &Path| {
            roots
                .iter()
                .filter(|r| file.starts_with(r))
                .max_by_key(|r| r.components().count())
        };
        let says = |file: &Path, what: &str| {
            read_capped(&inventory.root.join(file)).is_some_and(|text| text.contains(what))
        };
        let mut found = Vec::new();
        for root in &roots {
            let mut files: Vec<PathBuf> = inventory
                .files
                .iter()
                .filter(|f| is_test_file(f) && owner(f) == Some(root))
                .cloned()
                .collect();
            files.sort();
            let reason = if inventory.files.contains(&root.join("bunfig.toml")) {
                "bunfig.toml"
            } else if says(&root.join("package.json"), "bun test") {
                "bun test in package.json"
            } else if files.iter().any(|f| says(f, "bun:test")) {
                "tests import bun:test"
            } else {
                continue;
            };
            found.push(Detection {
                root: root.clone(),
                reason: reason.into(),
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
            let (cases, dynamic) = read_cases(&text);
            for line in dynamic {
                out.warnings.push(format!(
                    "{}:{line} dynamic case name not read",
                    path.display()
                ));
            }
            for (key, title, line) in cases {
                out.declarations.push(Declaration {
                    identity: Identity {
                        provider: ID.into(),
                        root: root.clone(),
                        path: relative.to_path_buf(),
                        key,
                    },
                    label: title,
                    line,
                    relation: relation(path, &[], file),
                    links: Vec::new(),
                });
            }
        }
        Ok(out)
    }
}

/// The names `bun test` picks up by itself.
fn is_test_file(path: &Path) -> bool {
    let code = path.extension().is_some_and(|e| {
        ["ts", "tsx", "js", "jsx", "mts", "cts", "mjs", "cjs"]
            .iter()
            .any(|known| e == *known)
    });
    let marked = path.file_stem().and_then(|s| s.to_str()).is_some_and(|s| {
        [".test", "_test", ".spec", "_spec"]
            .iter()
            .any(|mark| s.len() > mark.len() && s.ends_with(mark))
    });
    code && marked && path.components().all(|c| c.as_os_str() != "node_modules")
}
