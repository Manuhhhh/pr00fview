//! What Blood functions and types promise, read from the sources, as two integrations: the
//! `needs` and `fails` effects, and the refinements (`requires`, `ensures` and refinement types).
//! A row here is a declaration, not a result of this app: the compiler checks effects, and the
//! program checks the rest as it runs.
use std::{collections::HashSet, path::Path};

use pr00fview_core::{
    domain::panel::{Category, Declaration, Identity, relation},
    ports::{
        extension::{Detection, Discovery, Inventory, Provider, ProviderError},
        files::FileReader,
    },
};

use crate::blood_tests::BloodTests;

/// The id the effects were enabled under when they were listed with the refinements.
pub const EFFECTS_ID: &str = "blood-contracts";
pub const REFINEMENTS_ID: &str = "blood-refinements";

/// A longer clause is cut: it is a row of a list.
const MAX_LABEL: usize = 160;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Effect,
    Refinement,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct BloodEffects;

impl Provider for BloodEffects {
    fn id(&self) -> &str {
        EFFECTS_ID
    }

    fn category(&self) -> Category {
        Category::Effects
    }

    /// The same packages its tests are read from.
    fn detect(&self, inventory: &Inventory) -> Result<Vec<Detection>, ProviderError> {
        BloodTests.detect(inventory)
    }

    fn discover(
        &self,
        detection: &Detection,
        file: &Path,
        reader: &dyn FileReader,
    ) -> Result<Discovery, ProviderError> {
        discover(Kind::Effect, EFFECTS_ID, detection, file, reader)
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct BloodRefinements;

impl Provider for BloodRefinements {
    fn id(&self) -> &str {
        REFINEMENTS_ID
    }

    fn category(&self) -> Category {
        Category::Refinements
    }

    /// The same packages its tests are read from.
    fn detect(&self, inventory: &Inventory) -> Result<Vec<Detection>, ProviderError> {
        BloodTests.detect(inventory)
    }

    fn discover(
        &self,
        detection: &Detection,
        file: &Path,
        reader: &dyn FileReader,
    ) -> Result<Discovery, ProviderError> {
        discover(Kind::Refinement, REFINEMENTS_ID, detection, file, reader)
    }
}

fn discover(
    kind: Kind,
    id: &str,
    detection: &Detection,
    file: &Path,
    reader: &dyn FileReader,
) -> Result<Discovery, ProviderError> {
    let root = &detection.root;
    let open = detection.files.iter().find(|f| *f == file);
    let mut seen = HashSet::new();
    let mut out = Discovery::default();
    for path in open.into_iter().chain(&detection.files) {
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
        let listed = clauses(&text).into_iter().filter(|c| c.0 == kind);
        for (at, (_, function, clause, line)) in listed.enumerate() {
            out.declarations.push(Declaration {
                identity: Identity {
                    provider: id.into(),
                    root: root.clone(),
                    path: relative.to_path_buf(),
                    key: format!("{function}#{at}"),
                },
                label: format!("{function}: {clause}"),
                line,
                relation: relation(path, &[], file),
                links: Vec::new(),
            });
        }
    }
    Ok(out)
}

/// `source` with comments and the contents of literals blanked, byte for byte.
fn code(source: &str) -> String {
    let mut out = source.as_bytes().to_vec();
    let mut at = 0;
    while at < source.len() {
        let rest = &source[at..];
        let closed = |from: usize, end: &str| {
            rest[from..]
                .find(end)
                .map_or(rest.len(), |found| from + found + end.len())
        };
        let taken = if rest.starts_with("//") {
            rest.find('\n').unwrap_or(rest.len())
        } else if rest.starts_with("/*") {
            closed(2, "*/")
        } else if rest.starts_with("\"\"\"") {
            closed(3, "\"\"\"")
        } else if rest.starts_with("r\"") {
            closed(2, "\"")
        } else if let Some(string) = rest.strip_prefix('"') {
            let mut escaped = false;
            string
                .find(|c| {
                    let end = c == '"' && !escaped;
                    escaped = c == '\\' && !escaped;
                    end
                })
                .map_or(rest.len(), |found| found + 2)
        } else if let Some(literal) = ["'\"'", "'{'", "'}'", "';'"]
            .iter()
            .find(|c| rest.starts_with(**c))
        {
            literal.len()
        } else {
            at += rest.chars().next().map_or(1, char::len_utf8);
            continue;
        };
        for byte in &mut out[at..at + taken] {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
        at += taken;
    }
    // Whole characters were blanked, so what is left is still text.
    String::from_utf8(out).unwrap_or_default()
}

fn word_at(code: &str, at: usize) -> &str {
    let rest = &code[at..];
    let end = rest
        .find(|c: char| !c.is_alphanumeric() && c != '_')
        .unwrap_or(rest.len());
    &rest[..end]
}

/// Where the clause that starts at `from` ends: before the body, the next clause or the next
/// item. A block that opens it, as in `ensures { r => … }`, is part of it.
fn clause_end(code: &str, from: usize) -> usize {
    let mut depth = 0_usize;
    let mut block = false;
    let mut previous = ' ';
    let mut empty = true;
    for (offset, c) in code[from..].char_indices() {
        let at = from + offset;
        match c {
            '{' if depth == 0 && !empty => return at,
            '{' | '(' | '[' => {
                block |= depth == 0 && empty && c == '{';
                depth += 1;
            }
            '}' | ')' | ']' => {
                let Some(less) = depth.checked_sub(1) else {
                    return at;
                };
                depth = less;
                if depth == 0 && block {
                    return at + 1;
                }
            }
            ';' if depth == 0 => return at,
            _ if depth == 0 && c.is_alphabetic() && !previous.is_alphanumeric() => {
                let next = ["requires", "ensures", "needs", "fails", "fn"];
                if previous != '_' && previous != '.' && next.contains(&word_at(code, at)) {
                    return at;
                }
            }
            _ => {}
        }
        empty &= c.is_whitespace();
        previous = c;
    }
    code.len()
}

/// Each clause with its kind, the function or type that declares it and its line.
fn clauses(source: &str) -> Vec<(Kind, String, String, usize)> {
    let code = code(source);
    let mut found = Vec::new();
    let mut function: Option<&str> = None;
    let mut at = 0;
    while at < code.len() {
        let word = word_at(&code, at);
        if word.is_empty() {
            at += code[at..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        match word {
            "fn" => {
                let name = at + 2 + code[at + 2..].len() - code[at + 2..].trim_start().len();
                // `fn(u64)` is a type, not a declaration.
                let name = word_at(&code, name);
                if !name.is_empty() {
                    function = Some(name);
                }
            }
            // `type Name = u64 where self <= 100`, a refinement type.
            "type" => {
                let line_end = code[at..].find('\n').map_or(code.len(), |n| at + n);
                let declared = &code[at + word.len()..line_end];
                let name = word_at(declared.trim_start(), 0);
                if let Some(place) = declared.find(" where ").filter(|_| !name.is_empty()) {
                    let from = at + word.len() + place + 1;
                    let clause = source[from..line_end]
                        .split(" //")
                        .next()
                        .unwrap_or_default();
                    let clause = clause.trim().chars().take(MAX_LABEL).collect();
                    let line = code[..at].matches('\n').count() + 1;
                    found.push((Kind::Refinement, name.to_owned(), clause, line));
                    at = line_end;
                    continue;
                }
            }
            "requires" | "ensures" | "needs" | "fails" => {
                // An effect row is always in braces.
                let opens = code[at + word.len()..].trim_start().starts_with('{');
                let effect = matches!(word, "needs" | "fails");
                if let Some(function) = function.filter(|_| !effect || opens) {
                    let end = clause_end(&code, at + word.len());
                    // Comments are left out of what is shown; literals are kept.
                    let shown: Vec<_> = source[at..end]
                        .lines()
                        .map(|line| line.split(" //").next().unwrap_or(line).trim())
                        .collect();
                    let clause = shown.join(" ").trim().chars().take(MAX_LABEL).collect();
                    let line = code[..at].matches('\n').count() + 1;
                    let kind = if effect {
                        Kind::Effect
                    } else {
                        Kind::Refinement
                    };
                    found.push((kind, function.to_owned(), clause, line));
                    at = end;
                    continue;
                }
            }
            _ => {}
        }
        at += word.len();
    }
    found
}

#[cfg(test)]
mod tests {
    use super::{Kind, clauses};

    #[test]
    fn every_contract_effect_and_refinement_is_listed_with_its_owner_and_line() {
        let source = "// requires nothing\n\
            fn percent(part: u64, total: u64) -> u64\n\
            \x20   requires total > 0 // the caller's duty\n\
            \x20   requires part <= total\n\
            \x20   ensures { r => r <= 100 }\n\
            {\n    log(\"requires { ensures\");\n    part * 100 / total\n}\n\
            fn plain(f: fn(u64) -> u64) {}\n\
            fn one(x: u64) -> u64 requires x > 0 needs { Stdio } fails { Bad } { x }\n\
            type Percent = u64 where self <= 100 // a note\n\
            type Plain = u64\n";
        let found = clauses(source);
        let shown: Vec<_> = found
            .iter()
            .map(|(kind, f, c, line)| (*kind, f.as_str(), c.as_str(), *line))
            .collect();
        assert_eq!(
            shown,
            [
                (Kind::Refinement, "percent", "requires total > 0", 3),
                (Kind::Refinement, "percent", "requires part <= total", 4),
                (Kind::Refinement, "percent", "ensures { r => r <= 100 }", 5),
                (Kind::Refinement, "one", "requires x > 0", 11),
                (Kind::Effect, "one", "needs { Stdio }", 11),
                (Kind::Effect, "one", "fails { Bad }", 11),
                (Kind::Refinement, "Percent", "where self <= 100", 12),
            ]
        );
    }
}
