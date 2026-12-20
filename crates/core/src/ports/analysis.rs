//! Analysis ports: extract symbols from source text.
use crate::domain::symbols::{RustFn, Theorem};

pub trait FunctionScanner {
    fn functions(&self, rust_source: &str) -> Vec<RustFn>;
}

pub trait TheoremScanner {
    fn theorems(&self, lean_source: &str) -> Vec<Theorem>;
}
