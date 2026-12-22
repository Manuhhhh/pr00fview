//! A finding a tool reports about a line. It is never verification evidence.

/// Ordered from the most to the least serious.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    /// Counted from 1.
    pub line: usize,
    pub severity: Severity,
    pub message: String,
    /// The name of the tool that says so.
    pub source: String,
}
