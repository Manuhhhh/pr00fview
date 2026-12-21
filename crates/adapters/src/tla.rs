//! TLA-ts provider: detection and discovery of separate TLA-ts models.
//!
//! Reading only, from names and saved text; no process is started. TLA-ts reports a single
//! result per model (only the first violated invariant), so every model gets a warning and
//! no verdict is ever attached to a property row.
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use proofview_core::{
    domain::panel::{Category, Declaration, Identity, Relation},
    ports::{
        extension::{Detection, Discovery, Inventory, Provider, ProviderError},
        files::FileReader,
    },
};

pub const ID: &str = "tla-ts";

/// Longest expression shown in a label.
const LABEL_EXPR_MAX: usize = 40;

#[derive(Debug, Clone, Copy, Default)]
pub struct TlaTs;

impl Provider for TlaTs {
    fn id(&self) -> &str {
        ID
    }

    fn category(&self) -> Category {
        Category::Properties
    }

    fn detect(&self, inventory: &Inventory) -> Result<Vec<Detection>, ProviderError> {
        let package_roots: Vec<&Path> = inventory
            .files
            .iter()
            .filter(|f| f.file_name().is_some_and(|n| n == "package.json"))
            .map(|f| f.parent().unwrap_or(Path::new("")))
            .collect();
        let mut by_root: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
        for file in inventory.files.iter().filter(|f| is_model_name(f)) {
            let dir = file.parent().unwrap_or(Path::new(""));
            let root = package_roots
                .iter()
                .filter(|r| dir.starts_with(r))
                .max_by_key(|r| r.components().count())
                .map_or(dir, |r| *r);
            by_root
                .entry(root.to_path_buf())
                .or_default()
                .push(file.clone());
        }
        Ok(by_root
            .into_iter()
            .map(|(root, mut files)| {
                files.sort();
                let names: Vec<String> = files
                    .iter()
                    .filter_map(|f| f.file_name()?.to_str().map(str::to_owned))
                    .collect();
                Detection {
                    root,
                    reason: format!("{} (separate model)", names.join(", ")),
                    files,
                }
            })
            .collect())
    }

    fn discover(
        &self,
        detection: &Detection,
        _file: &Path,
        reader: &dyn FileReader,
    ) -> Result<Discovery, ProviderError> {
        let mut found = Discovery::default();
        for model in detection.files.iter().filter(|f| is_ts(f)) {
            let shown = model.display();
            let text = match reader.read(model) {
                Ok(bytes) => match String::from_utf8(bytes) {
                    Ok(text) => text,
                    Err(_) => {
                        found
                            .warnings
                            .push(format!("{shown}: not valid UTF-8, not read"));
                        continue;
                    }
                },
                Err(err) => {
                    found.warnings.push(format!("{shown}: cannot read ({err})"));
                    continue;
                }
            };
            let path = model.strip_prefix(&detection.root).unwrap_or(model);
            let (properties, warnings) = read_model(&text);
            for property in properties {
                found.declarations.push(Declaration {
                    identity: Identity {
                        provider: ID.to_owned(),
                        root: detection.root.clone(),
                        path: path.to_path_buf(),
                        key: property.name.clone(),
                    },
                    label: property.label(),
                    line: property.line,
                    relation: Relation::Unlinked,
                    links: Vec::new(),
                });
            }
            found.warnings.extend(
                warnings
                    .into_iter()
                    .map(|(line, what)| format!("{shown}:{line} {what}")),
            );
            found.warnings.push(format!(
                "{shown}: result applies to the whole model, not to each property"
            ));
        }
        Ok(found)
    }
}

fn is_ts(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "ts")
}

fn is_model_name(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.ends_with(".tla.ts") && n.len() > ".tla.ts".len())
}

struct Property {
    name: String,
    expr: String,
    line: usize,
}

impl Property {
    fn label(&self) -> String {
        if self.expr.chars().count() <= LABEL_EXPR_MAX {
            format!("{} · {}", self.name, self.expr)
        } else {
            self.name.clone()
        }
    }
}

/// Properties in source order, and `(line, message)` for syntax that could not be read.
fn read_model(text: &str) -> (Vec<Property>, Vec<(usize, &'static str)>) {
    let lines: Vec<&str> = text.lines().collect();
    let mut properties = Vec::new();
    let mut warnings = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let Some(after) = line.strip_prefix("export") else {
            continue;
        };
        if !after.starts_with(char::is_whitespace) && !after.starts_with(['{', '*']) {
            continue;
        }
        let number = index + 1;
        // The declaration runs until the next top-level `export`.
        let end = lines[index + 1..]
            .iter()
            .position(|l| l.starts_with("export"))
            .map_or(lines.len(), |n| index + 1 + n);
        let chunk = lines[index..end].join("\n");
        let rest = chunk["export".len()..].trim_start();
        let outcome = if rest.starts_with("default") || rest.starts_with(['{', '*']) {
            Outcome::Unreadable
        } else if let Some(decl) = rest.strip_prefix("const ") {
            read_const(decl.trim_start())
        } else if let Some(decl) = rest.strip_prefix("function ") {
            read_function(decl.trim_start())
        } else {
            Outcome::Skip
        };
        match outcome {
            Outcome::Property(name, expr) => properties.push(Property {
                name,
                expr,
                line: number,
            }),
            Outcome::Unreadable => warnings.push((number, "property not read")),
            Outcome::Skip => {}
        }
    }
    (properties, warnings)
}

enum Outcome {
    Property(String, String),
    /// Readable, but not a property (an action, a value, a type).
    Skip,
    /// Syntax this reader cannot classify.
    Unreadable,
}

fn read_const(decl: &str) -> Outcome {
    let Some(name) = identifier(decl) else {
        return Outcome::Unreadable;
    };
    let after_name = decl[name.len()..].trim_start();
    // Optional type annotation is not supported by this cheap reader.
    let Some(init) = after_name
        .strip_prefix('=')
        .filter(|i| !i.starts_with(['=', '>']))
    else {
        return if after_name.starts_with(':') {
            Outcome::Unreadable
        } else {
            Outcome::Skip
        };
    };
    let init = init.trim_start();
    if !init.starts_with('(') && !init.starts_with("async") {
        return Outcome::Skip;
    }
    let Some((params, body)) = init.split_once("=>") else {
        return Outcome::Unreadable;
    };
    if params.trim() != "()" {
        return Outcome::Skip;
    }
    body_outcome(name, body)
}

fn read_function(decl: &str) -> Outcome {
    let Some(name) = identifier(decl) else {
        return Outcome::Unreadable;
    };
    let after = decl[name.len()..].trim_start();
    let Some(body) = after.strip_prefix('(').map(str::trim_start) else {
        return Outcome::Unreadable;
    };
    let Some(body) = body.strip_prefix(')') else {
        return Outcome::Skip;
    };
    if !body.trim_start().starts_with('{') {
        return Outcome::Unreadable;
    }
    body_outcome(name, body)
}

/// A body is a property when it is a recognizable boolean expression, or a block that only
/// returns one. Any other block is an action.
fn body_outcome(name: &str, body: &str) -> Outcome {
    let body = body.trim();
    if let Some(block) = body.strip_prefix('{') {
        let Some(inner) = balanced_block(block) else {
            return Outcome::Unreadable;
        };
        let inner = strip_trailing(inner);
        return match inner.strip_prefix("return ").map(str::trim) {
            Some(expr) if is_boolean(expr) => Outcome::Property(name.to_owned(), collapse(expr)),
            _ => Outcome::Skip,
        };
    }
    let expr = expression(body);
    if is_boolean(&expr) {
        Outcome::Property(name.to_owned(), expr)
    } else {
        Outcome::Skip
    }
}

/// Text up to the `}` that closes an already opened block, or `None` when it never closes.
fn balanced_block(text: &str) -> Option<&str> {
    let mut depth = 1usize;
    for (i, c) in text.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&text[..i]);
                }
            }
            _ => {}
        }
    }
    None
}

/// First statement of an expression body: continues over lines ending in a binary operator.
fn expression(body: &str) -> String {
    let mut out = String::new();
    for line in body.lines() {
        let line = line.split("//").next().unwrap_or("").trim();
        if line.is_empty() && out.is_empty() {
            continue;
        }
        if line.is_empty() {
            break;
        }
        out.push(' ');
        out.push_str(line);
        if !(line.ends_with("&&") || line.ends_with("||") || line.ends_with("=>")) {
            break;
        }
    }
    collapse(strip_trailing(&out))
}

fn strip_trailing(text: &str) -> &str {
    text.trim().trim_end_matches(';').trim()
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn identifier(text: &str) -> Option<&str> {
    let end = text
        .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .unwrap_or(text.len());
    let name = &text[..end];
    (!name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit())).then_some(name)
}

/// Cheap check: `true`/`false`, a negation, or a comparison/logical operator, and no assignment.
fn is_boolean(expr: &str) -> bool {
    let expr = expr.trim();
    if expr.is_empty() {
        return false;
    }
    if matches!(expr, "true" | "false") {
        return true;
    }
    let mut masked = expr.to_owned();
    for op in ["===", "!==", "==", "!=", "<=", ">=", "=>"] {
        masked = masked.replace(op, "  ");
    }
    if masked.contains('=') || expr.contains('{') || expr.contains(';') {
        return false;
    }
    let comparison = ["<", ">", "&&", "||"].iter().any(|op| masked.contains(op))
        || expr.contains("===")
        || expr.contains("!==")
        || expr.contains("==")
        || expr.contains("!=")
        || expr.contains("<=")
        || expr.contains(">=");
    comparison || expr.starts_with('!')
}
