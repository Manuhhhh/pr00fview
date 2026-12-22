//! Colored spans over text. Pure data; the colors come from whoever highlights.

/// A colored run inside one line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    /// Byte offsets inside one line, without its terminator.
    pub start: usize,
    pub end: usize,
    /// `0xRRGGBB`; `None` keeps the default text color.
    pub color: Option<u32>,
    pub bold: bool,
    pub italic: bool,
}

/// Spans of one line, ordered and non-overlapping.
pub type LineSpans = Vec<Span>;

/// What a highlighter picks the language from: the file's whole name, since grammars may
/// claim names without a suffix (`Makefile`). A name that is not UTF-8 gives its suffix.
pub fn language_name(path: &std::path::Path) -> &str {
    path.file_name()
        .and_then(|name| name.to_str())
        .or_else(|| path.extension().and_then(|suffix| suffix.to_str()))
        .unwrap_or_default()
}

/// Shapes `spans` to `text`: exactly one entry per line, and only spans that are non-empty,
/// inside their line and on character boundaries. Whatever else a highlighter returns is dropped.
pub fn fit(text: &str, spans: Vec<LineSpans>) -> Vec<LineSpans> {
    let mut spans = spans.into_iter();
    text.lines()
        .map(|line| {
            let mut end = 0;
            let mut kept = Vec::new();
            for s in spans.next().unwrap_or_default() {
                let valid = s.start >= end
                    && s.start < s.end
                    && s.end <= line.len()
                    && line.is_char_boundary(s.start)
                    && line.is_char_boundary(s.end);
                if valid {
                    end = s.end;
                    kept.push(s);
                }
            }
            kept
        })
        .collect()
}
