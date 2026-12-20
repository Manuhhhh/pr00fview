//! Port: color text by language. Failure to color is not an error; return no spans.

use crate::domain::highlight::LineSpans;

pub trait Highlighter {
    /// Spans for `text`, one entry per line, for the language of a file `extension`
    /// (`rs`, `lean`). An unknown language or a failure gives empty lines.
    fn highlight(&self, extension: &str, text: &str) -> Vec<LineSpans>;
}
