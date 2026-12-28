//! Use case: load a Rust file and a Lean spec, and link each function to the theorems that name it.
use std::{collections::HashSet, io, path::Path};

use super::workspace::Target;

use crate::{
    domain::{
        highlight::{LineSpans, fit, language_name},
        link::{Linked, link},
        symbols::Theorem,
    },
    ports::{
        analysis::{FunctionScanner, TheoremScanner},
        files::FileReader,
        highlight::Highlighter,
    },
};

/// Review data for presentation. Holds no I/O handles.
#[derive(Debug, Clone)]
pub struct Review {
    pub source: String,
    pub linked: Vec<Linked>,
    /// One entry per line of `source`.
    pub source_spans: Vec<LineSpans>,
    /// `[function][contract]`: one entry per line of that contract's statement.
    pub statement_spans: Vec<Vec<Vec<LineSpans>>>,
    /// Names the Lean files declare more than once, linked or not.
    pub shared_names: Vec<String>,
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
    highlighter: &dyn Highlighter,
    target: &Target,
) -> io::Result<Review> {
    let source = read_text(files, &target.rust)?;
    let mut found = Vec::new();
    for path in &target.lean {
        found.extend(theorems.theorems(&read_text(files, path)?));
    }
    let shared_names = declared_again(&found);
    let linked = link(&target.module, &functions.functions(&source), &found);
    let source_spans = fit(
        &source,
        highlighter.highlight(language_name(&target.rust), &source),
    );
    let statement_spans = linked
        .iter()
        .map(|l| {
            l.contracts
                .iter()
                .map(|c| fit(&c.statement, highlighter.highlight("lean", &c.statement)))
                .collect()
        })
        .collect();
    Ok(Review {
        source,
        linked,
        source_spans,
        statement_spans,
        shared_names,
    })
}

fn declared_again(theorems: &[Theorem]) -> Vec<String> {
    let mut seen = HashSet::new();
    theorems
        .iter()
        .filter(|theorem| !seen.insert(theorem.name.as_str()))
        .map(|theorem| theorem.name.clone())
        .collect()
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
