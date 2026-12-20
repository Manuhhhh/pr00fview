//! Links Rust functions to the Lean theorems that mention them.
use crate::{
    lean::{Theorem, contains_word},
    rust::RustFn,
};

#[derive(Debug, Clone)]
pub struct Linked {
    pub function: RustFn,
    pub contracts: Vec<Theorem>,
}

/// Aeneas names a function `<module>.<fn>`; a theorem is a contract of that
/// function when its statement mentions the qualified name as a whole word.
pub fn link(module: &str, fns: &[RustFn], theorems: &[Theorem]) -> Vec<Linked> {
    fns.iter()
        .map(|f| {
            let qualified = format!("{module}.{}", f.name);
            Linked {
                function: f.clone(),
                contracts: theorems
                    .iter()
                    .filter(|t| contains_word(&t.statement, &qualified))
                    .cloned()
                    .collect(),
            }
        })
        .collect()
}
