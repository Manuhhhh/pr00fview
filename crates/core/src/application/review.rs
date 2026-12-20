//! Use case: load a Rust file and a Lean spec, and link each function to the theorems that name it.
use std::{io, path::Path};

use crate::{
    domain::link::{Linked, link},
    ports::{
        analysis::{FunctionScanner, TheoremScanner},
        files::FileReader,
    },
};

/// Review data for presentation. Holds no I/O handles.
#[derive(Debug, Clone)]
pub struct Review {
    pub source: String,
    pub linked: Vec<Linked>,
}

/// What the margin shows for a source line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineMark {
    NotAFunction,
    NoContract,
    HasSorry,
    Linked,
}

impl Review {
    pub fn mark(&self, line: usize) -> LineMark {
        match self.linked.iter().find(|l| l.function.line == line) {
            None => LineMark::NotAFunction,
            Some(l) if l.contracts.is_empty() => LineMark::NoContract,
            Some(l) if l.contracts.iter().any(|c| c.has_sorry) => LineMark::HasSorry,
            // Proof checking by Lean is a separate use case; this only reflects linking.
            Some(_) => LineMark::Linked,
        }
    }
}

pub fn load_review(
    files: &dyn FileReader,
    functions: &dyn FunctionScanner,
    theorems: &dyn TheoremScanner,
    rust_path: &Path,
    lean_path: &Path,
    module: &str,
) -> io::Result<Review> {
    let source = read_text(files, rust_path)?;
    let lean = read_text(files, lean_path)?;
    let theorems = theorems.theorems(&lean);
    let linked = link(module, &functions.functions(&source), &theorems);
    Ok(Review { source, linked })
}

fn read_text(files: &dyn FileReader, path: &Path) -> io::Result<String> {
    let bytes = files.read(path)?;
    String::from_utf8(bytes).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "stream did not contain valid UTF-8",
        )
    })
}
