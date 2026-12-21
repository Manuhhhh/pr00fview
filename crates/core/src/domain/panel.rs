//! What the review panel lists: declarations grouped by category. Pure: no I/O.
use std::path::PathBuf;

/// Kind of content a provider contributes. Declaration order is the tab order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Category {
    Tests,
    Properties,
    Theorems,
}

/// How a declaration relates to the file under review.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relation {
    /// Declared in the open file.
    DeclaredHere,
    /// Linked to the open file by an explicit rule.
    Explicit,
    /// Suggested only by a convention such as a shared file name. Never proof of a link.
    Possible,
    /// No known relation to the open file.
    Unlinked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Local declarations and known relations to the open file.
    File,
    /// Also declarations without a link.
    Project,
}

/// Provider, package root, relative path and local key (such as suite and case). `root` is
/// relative to the workspace and `path` to `root`, so `root.join(path)` is what the editor
/// opens. The line only navigates; it is not part of the identity.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Identity {
    pub provider: String,
    pub root: PathBuf,
    pub path: PathBuf,
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declaration {
    pub identity: Identity,
    pub label: String,
    /// 1-based line to navigate to.
    pub line: usize,
    pub relation: Relation,
}

impl Declaration {
    pub fn in_scope(&self, scope: Scope) -> bool {
        scope == Scope::Project || self.relation != Relation::Unlinked
    }
}
