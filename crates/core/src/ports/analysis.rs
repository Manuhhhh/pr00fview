//! Analysis ports: extract symbols from source text.
use crate::domain::symbols::{LeanScan, RustFn, Theorem};

pub trait FunctionScanner {
    fn functions(&self, rust_source: &str) -> Vec<RustFn>;
}

pub trait TheoremScanner {
    fn scan(&self, lean_source: &str) -> LeanScan;

    /// The theorems of [`Self::scan`]; what it could not read is left out.
    fn theorems(&self, lean_source: &str) -> Vec<Theorem> {
        self.scan(lean_source).theorems
    }
}
