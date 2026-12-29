//! The highlighters the window is wired with.
use crate::ui;
use pr00fview_core::{domain::highlight::LineSpans, ports::highlight::Highlighter};
use std::{
    collections::BTreeSet,
    sync::{Arc, PoisonError, RwLock},
};
use verify_core::highlight::{SyntectHighlighter, extensions_dir};

/// Colors only the first `lines` lines of any text but Lean statements, which are short. The
/// grammar state of that prefix is remembered, so coloring the whole file next costs only the
/// remaining lines.
/// Leaves a language uncolored while its native coloring is switched off.
pub(super) struct Switched(pub(super) Arc<dyn Highlighter + Send + Sync>);

/// The grammars in use, replaced as a whole when the installed extensions change.
pub(super) struct Grammars(RwLock<Arc<SyntectHighlighter>>);

impl Grammars {
    /// Those of `off` are left out.
    pub(super) fn new(off: BTreeSet<String>) -> Self {
        let first = SyntectHighlighter::without(extensions_dir(), off);
        Self(RwLock::new(Arc::new(first)))
    }

    fn current(&self) -> Arc<SyntectHighlighter> {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Reads them again, and gives what puts them in use: the window calls it for the last
    /// ones it asked for. What is being colored meanwhile ends with the ones it began with.
    pub(super) fn fresh(self: &Arc<Self>, off: BTreeSet<String>) -> Arc<dyn Fn() + Send + Sync> {
        let fresh = Arc::new(SyntectHighlighter::without(extensions_dir(), off));
        fresh.highlight("rs", "");
        let all = self.clone();
        Arc::new(move || {
            *all.0.write().unwrap_or_else(PoisonError::into_inner) = fresh.clone();
        })
    }
}

impl Highlighter for Grammars {
    fn highlight(&self, name: &str, text: &str) -> Vec<LineSpans> {
        self.current().highlight(name, text)
    }
}

impl Highlighter for Switched {
    fn highlight(&self, name: &str, text: &str) -> Vec<LineSpans> {
        if !ui::colored(name) {
            return text.lines().map(|_| Vec::new()).collect();
        }
        self.0.highlight(ui::read_as(name), text)
    }
}

pub(super) struct TopOnly<'a> {
    pub(super) inner: &'a dyn Highlighter,
    pub(super) lines: usize,
}

impl Highlighter for TopOnly<'_> {
    fn highlight(&self, extension: &str, text: &str) -> Vec<LineSpans> {
        if extension == "lean" {
            return self.inner.highlight(extension, text);
        }
        let end = text
            .split_inclusive('\n')
            .take(self.lines)
            .map(str::len)
            .sum();
        self.inner.highlight(extension, &text[..end])
    }
}
