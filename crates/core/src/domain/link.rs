//! Links Rust functions to the Lean theorems that mention them.
use std::collections::HashMap;

use super::symbols::{RustFn, Theorem, contains_word, is_ident};

#[derive(Debug, Clone)]
pub struct Linked {
    pub function: RustFn,
    pub contracts: Vec<Theorem>,
}

/// Aeneas names a function `<module>.<fn>`; a theorem is a contract of that
/// function when its statement mentions the qualified name as a whole word.
///
/// A whole-word occurrence is exactly one maximal run of identifier characters, so each
/// statement is split into runs once and a function is a lookup: O(statement bytes +
/// functions) instead of every statement scanned for every function. A name with a
/// character outside the identifier set cannot be a run and keeps the direct scan.
pub fn link(module: &str, fns: &[RustFn], theorems: &[Theorem]) -> Vec<Linked> {
    let mut runs: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, theorem) in theorems.iter().enumerate() {
        for run in ident_runs(&theorem.statement) {
            let seen = runs.entry(run).or_default();
            if seen.last() != Some(&index) {
                seen.push(index);
            }
        }
    }
    fns.iter()
        .map(|f| {
            let qualified = format!("{module}.{}", f.name);
            let contracts = if qualified.chars().all(is_ident) {
                runs.get(qualified.as_str())
                    .into_iter()
                    .flatten()
                    .map(|&i| theorems[i].clone())
                    .collect()
            } else {
                theorems
                    .iter()
                    .filter(|t| contains_word(&t.statement, &qualified))
                    .cloned()
                    .collect()
            };
            Linked {
                function: f.clone(),
                contracts,
            }
        })
        .collect()
}

/// Maximal runs of identifier characters in `text`.
fn ident_runs(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !is_ident(c))
        .filter(|run| !run.is_empty())
}
